use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Serialize;

use crate::config::{AgentConfig, WebKeyAccess};
use crate::{app_error, AppResult};

use super::{ApiError, ApiState};

#[derive(Clone)]
pub(super) struct ApiKey {
    pub(super) name: Arc<str>,
    pub(super) token: Arc<str>,
    pub(super) access: WebKeyAccess,
}

impl ApiKey {
    pub(super) fn new(name: impl Into<Arc<str>>, token: String, access: WebKeyAccess) -> Self {
        Self {
            name: name.into(),
            token: Arc::from(token),
            access,
        }
    }

    pub(super) fn token(&self) -> &str {
        &self.token
    }
}

pub(super) fn load_api_keys(config: &AgentConfig) -> AppResult<Vec<ApiKey>> {
    let mut keys = Vec::new();
    if let Some(path) = std::env::var_os("OPENAPC_API_TOKEN_FILE")
        .map(PathBuf::from)
        .or_else(|| config.web_token_file.clone())
    {
        keys.push(load_api_key(
            "default",
            &path,
            legacy_api_key_access(config),
        )?);
    }

    for (name, key) in &config.web_keys {
        let path = key
            .token_file
            .as_ref()
            .ok_or_else(|| app_error(format!("web.auth.keys.{name}.token_file is required")))?;
        if keys
            .iter()
            .any(|existing: &ApiKey| existing.name.as_ref() == name)
        {
            return Err(app_error(format!("duplicate web API key name: {name}")));
        }
        keys.push(load_api_key(name, path, key.access)?);
    }

    if keys.is_empty() {
        return Err(app_error(
            "web API is enabled but no bearer token files are configured",
        ));
    }
    ensure_unique_api_key_tokens(&keys)?;
    Ok(keys)
}

fn legacy_api_key_access(config: &AgentConfig) -> WebKeyAccess {
    if let Some(access) = config.web_token_access {
        return access;
    }
    if !config.web_keys.is_empty() {
        return WebKeyAccess::ReadOnly;
    }
    if config.web_allow_power_off {
        WebKeyAccess::PowerOff
    } else if config.web_allow_writes {
        WebKeyAccess::Write
    } else {
        WebKeyAccess::ReadOnly
    }
}

fn ensure_unique_api_key_tokens(keys: &[ApiKey]) -> AppResult<()> {
    for (index, key) in keys.iter().enumerate() {
        if keys[..index]
            .iter()
            .any(|existing| existing.token == key.token)
        {
            return Err(app_error(format!(
                "web API key {} duplicates another configured token",
                key.name
            )));
        }
    }
    Ok(())
}

fn load_api_key(name: &str, path: &Path, access: WebKeyAccess) -> AppResult<ApiKey> {
    let token = fs::read_to_string(path)?;
    let token = token.trim().to_string();
    if token.is_empty() {
        Err(app_error(format!(
            "web API bearer token file {} is empty",
            path.display()
        )))
    } else {
        Ok(ApiKey::new(name, token, access))
    }
}

#[derive(Clone)]
pub(super) struct AuthenticatedKey {
    pub(super) name: Arc<str>,
    pub(super) access: WebKeyAccess,
}

impl AuthenticatedKey {
    #[cfg(test)]
    pub(super) fn for_test(access: WebKeyAccess) -> Self {
        Self {
            name: Arc::from("test"),
            access,
        }
    }

    pub(super) fn allows_writes(&self) -> bool {
        self.access.allows_writes()
    }

    pub(super) fn allows_power_off(&self) -> bool {
        self.access.allows_power_off()
    }
}

pub(super) async fn require_bearer_token(
    State(state): State<Arc<ApiState>>,
    mut request: Request,
    next: Next,
) -> Response {
    let authenticated = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .and_then(|token| authenticate_key(&state.api_keys, token));

    if let Some(key) = authenticated {
        request.extensions_mut().insert(key);
        next.run(request).await
    } else {
        ApiError::new(StatusCode::UNAUTHORIZED, "missing or invalid bearer token").into_response()
    }
}

pub(super) async fn session(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
) -> Json<AuthSessionResponse> {
    let config = state.config();
    Json(AuthSessionResponse {
        key_name: key.name.to_string(),
        access: key.access.as_str(),
        can_read: true,
        can_write: config.web_allow_writes && key.allows_writes(),
        can_power_off: config.web_allow_power_off && key.allows_power_off(),
    })
}

fn authenticate_key(keys: &[ApiKey], token: &str) -> Option<AuthenticatedKey> {
    keys.iter()
        .find(|key| constant_time_token_eq(key.token(), token))
        .map(|key| AuthenticatedKey {
            name: key.name.clone(),
            access: key.access,
        })
}

fn constant_time_token_eq(expected: &str, actual: &str) -> bool {
    if expected.len() != actual.len() {
        return false;
    }
    expected
        .as_bytes()
        .iter()
        .zip(actual.as_bytes())
        .fold(0_u8, |difference, (left, right)| {
            difference | (left ^ right)
        })
        == 0
}

#[derive(Debug, Serialize)]
pub(super) struct AuthSessionResponse {
    key_name: String,
    access: &'static str,
    can_read: bool,
    can_write: bool,
    can_power_off: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authenticates_the_matching_key_and_preserves_its_access() {
        let keys = [
            ApiKey::new("viewer", "viewer-token".to_string(), WebKeyAccess::ReadOnly),
            ApiKey::new("admin", "admin-token".to_string(), WebKeyAccess::PowerOff),
        ];

        let authenticated = authenticate_key(&keys, "admin-token").expect("admin key");
        assert_eq!(authenticated.name.as_ref(), "admin");
        assert!(authenticated.allows_writes());
        assert!(authenticated.allows_power_off());
        assert!(authenticate_key(&keys, "wrong-token").is_none());
    }

    #[test]
    fn duplicate_api_key_tokens_are_rejected() {
        let keys = [
            ApiKey::new("viewer", "same-token".to_string(), WebKeyAccess::ReadOnly),
            ApiKey::new("admin", "same-token".to_string(), WebKeyAccess::PowerOff),
        ];

        let error = ensure_unique_api_key_tokens(&keys).expect_err("duplicate token");
        assert!(error.to_string().contains("admin"));
        assert!(error.to_string().contains("duplicates"));
    }

    #[test]
    fn explicit_legacy_key_access_overrides_compatibility_fallback() {
        let explicit_read_only = AgentConfig {
            web_token_access: Some(WebKeyAccess::ReadOnly),
            web_allow_writes: true,
            web_allow_power_off: true,
            ..AgentConfig::default()
        };
        assert_eq!(
            legacy_api_key_access(&explicit_read_only),
            WebKeyAccess::ReadOnly
        );

        let legacy_power_off = AgentConfig {
            web_allow_power_off: true,
            ..AgentConfig::default()
        };
        assert_eq!(
            legacy_api_key_access(&legacy_power_off),
            WebKeyAccess::PowerOff
        );

        let mut named_keys = std::collections::BTreeMap::new();
        named_keys.insert(
            "operator".to_string(),
            crate::config::WebKeyConfig {
                token_file: Some(PathBuf::from("/etc/openapc/keys/op.token")),
                access: WebKeyAccess::Write,
            },
        );
        let default_with_named = AgentConfig {
            web_allow_writes: true,
            web_allow_power_off: true,
            web_keys: named_keys,
            ..AgentConfig::default()
        };
        assert_eq!(
            legacy_api_key_access(&default_with_named),
            WebKeyAccess::ReadOnly
        );
    }
}
