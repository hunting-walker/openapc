use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::State;
use axum::http::header::{ALLOW, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};

use crate::config::AgentConfig;
use crate::{app_error, AppResult};

use super::ApiState;

const X_CONTENT_TYPE_OPTIONS: HeaderName = HeaderName::from_static("x-content-type-options");
const NOSNIFF: HeaderValue = HeaderValue::from_static("nosniff");
const ALLOW_GET_HEAD: HeaderValue = HeaderValue::from_static("GET, HEAD");
const CACHE_IMMUTABLE: HeaderValue =
    HeaderValue::from_static("public, max-age=31536000, immutable");
const CACHE_NO_CACHE: HeaderValue = HeaderValue::from_static("no-cache");
const CACHE_STATIC: HeaderValue = HeaderValue::from_static("public, max-age=3600");

#[cfg(feature = "embedded-ui")]
mod embedded {
    include!(concat!(env!("OUT_DIR"), "/embedded_ui_assets.rs"));

    pub(super) fn get(relative_path: &str) -> Option<&'static [u8]> {
        EMBEDDED_UI_ASSETS
            .binary_search_by_key(&relative_path, |(path, _)| *path)
            .ok()
            .map(|index| EMBEDDED_UI_ASSETS[index].1)
    }
}

#[derive(Clone, Debug)]
pub(super) enum FrontendAssets {
    Directory(Arc<PathBuf>),
    #[cfg(feature = "embedded-ui")]
    Embedded,
    #[cfg_attr(feature = "embedded-ui", allow(dead_code))]
    None,
}

impl FrontendAssets {
    pub(super) fn from_config(config: &AgentConfig) -> AppResult<Self> {
        if let Some(dir) = &config.web_static_dir {
            return Self::from_directory(dir);
        }
        Ok(Self::default_without_directory())
    }

    pub(super) fn from_directory(dir: &Path) -> AppResult<Self> {
        let canonical = fs::canonicalize(dir)
            .map_err(|err| app_error(format!("invalid web.static_dir {}: {err}", dir.display())))?;
        if !canonical.is_dir() {
            return Err(app_error(format!(
                "web.static_dir {} is not a directory",
                canonical.display()
            )));
        }
        let index_path = canonical.join("index.html");
        let canonical_index = fs::canonicalize(&index_path).map_err(|_| {
            app_error(format!(
                "web.static_dir {} must contain index.html",
                canonical.display()
            ))
        })?;
        if !canonical_index.starts_with(&canonical) || !canonical_index.is_file() {
            return Err(app_error(format!(
                "web.static_dir {} must contain a readable index.html inside the directory",
                canonical.display()
            )));
        }
        Ok(Self::Directory(Arc::new(canonical)))
    }

    pub(super) fn default_without_directory() -> Self {
        #[cfg(feature = "embedded-ui")]
        {
            Self::Embedded
        }
        #[cfg(not(feature = "embedded-ui"))]
        {
            Self::None
        }
    }

    pub(super) fn is_enabled(&self) -> bool {
        !matches!(self, Self::None)
    }
}

pub(super) fn configured_ui_mode(config: &AgentConfig) -> &'static str {
    if config.web_static_dir.is_some() {
        "directory"
    } else if cfg!(feature = "embedded-ui") {
        "embedded"
    } else {
        "disabled"
    }
}

pub(super) fn describe_ui_mode(config: &AgentConfig) -> String {
    if let Some(dir) = &config.web_static_dir {
        format!("web UI: directory {}", dir.display())
    } else if cfg!(feature = "embedded-ui") {
        "web UI: embedded".to_string()
    } else {
        "web UI: disabled".to_string()
    }
}

enum AssetBytes {
    #[cfg(feature = "embedded-ui")]
    Static(&'static [u8]),
    Owned(Vec<u8>),
}

impl AssetBytes {
    fn len(&self) -> usize {
        match self {
            #[cfg(feature = "embedded-ui")]
            Self::Static(bytes) => bytes.len(),
            Self::Owned(bytes) => bytes.len(),
        }
    }

    fn into_body(self) -> Body {
        match self {
            #[cfg(feature = "embedded-ui")]
            Self::Static(bytes) => Body::from(bytes),
            Self::Owned(bytes) => Body::from(bytes),
        }
    }
}

pub(super) async fn serve_frontend(
    State(state): State<Arc<ApiState>>,
    method: Method,
    uri: Uri,
) -> Response {
    if method != Method::GET && method != Method::HEAD {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            [(ALLOW, ALLOW_GET_HEAD)],
            "Method Not Allowed",
        )
            .into_response();
    }

    let relative_path = match normalize_request_path(uri.path()) {
        Ok(path) => path,
        Err(status) => return status.into_response(),
    };

    let resolved = match &state.frontend {
        FrontendAssets::Directory(root) => {
            match load_directory_asset(root.clone(), relative_path).await {
                Ok(asset) => asset,
                Err(status) => return status.into_response(),
            }
        }
        #[cfg(feature = "embedded-ui")]
        FrontendAssets::Embedded => load_embedded_asset(&relative_path),
        FrontendAssets::None => None,
    };

    let Some((served_path, bytes)) = resolved else {
        return StatusCode::NOT_FOUND.into_response();
    };

    build_asset_response(&method, &served_path, bytes)
}

#[cfg(feature = "embedded-ui")]
fn load_embedded_asset(relative_path: &str) -> Option<(String, AssetBytes)> {
    if let Some(bytes) = embedded::get(relative_path) {
        return Some((relative_path.to_string(), AssetBytes::Static(bytes)));
    }
    if is_asset_like_path(relative_path) {
        return None;
    }
    embedded::get("index.html").map(|bytes| ("index.html".to_string(), AssetBytes::Static(bytes)))
}

async fn load_directory_asset(
    root: Arc<PathBuf>,
    relative_path: String,
) -> Result<Option<(String, AssetBytes)>, StatusCode> {
    tokio::task::spawn_blocking(move || read_directory_asset_sync(&root, &relative_path))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

fn read_directory_asset_sync(
    root: &Path,
    relative_path: &str,
) -> Result<Option<(String, AssetBytes)>, StatusCode> {
    if let Some(bytes) = read_regular_file_inside_root(root, relative_path)? {
        return Ok(Some((relative_path.to_string(), AssetBytes::Owned(bytes))));
    }
    if is_asset_like_path(relative_path) {
        return Ok(None);
    }
    match read_regular_file_inside_root(root, "index.html")? {
        Some(bytes) => Ok(Some(("index.html".to_string(), AssetBytes::Owned(bytes)))),
        None => Ok(None),
    }
}

fn read_regular_file_inside_root(
    root: &Path,
    relative_path: &str,
) -> Result<Option<Vec<u8>>, StatusCode> {
    let mut candidate = root.to_path_buf();
    for segment in relative_path.split('/') {
        candidate.push(segment);
    }

    let canonical = match fs::canonicalize(&candidate) {
        Ok(path) => path,
        Err(err) if err.kind() == ErrorKind::PermissionDenied => return Err(StatusCode::FORBIDDEN),
        Err(_) => return Ok(None),
    };

    if !canonical.starts_with(root) {
        return Err(StatusCode::FORBIDDEN);
    }
    if !canonical.is_file() {
        return Ok(None);
    }

    fs::read(&canonical)
        .map(Some)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

fn build_asset_response(method: &Method, served_path: &str, bytes: AssetBytes) -> Response {
    let content_type = HeaderValue::from_static(content_type_for_path(served_path));
    let cache_control = cache_control_for_path(served_path);
    let content_length = bytes.len();
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        bytes.into_body()
    };

    let mut response = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, content_type)
        .header(CACHE_CONTROL, cache_control)
        .header(X_CONTENT_TYPE_OPTIONS, NOSNIFF);

    if let Ok(length) = HeaderValue::from_str(&content_length.to_string()) {
        response = response.header(CONTENT_LENGTH, length);
    }

    response
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn normalize_request_path(raw_path: &str) -> Result<String, StatusCode> {
    let trimmed = raw_path.trim_start_matches('/');
    if trimmed.is_empty() {
        return Ok("index.html".to_string());
    }

    let mut segments = Vec::new();
    for raw_segment in trimmed.split('/') {
        if raw_segment.is_empty() {
            continue;
        }
        let decoded = percent_decode(raw_segment).ok_or(StatusCode::BAD_REQUEST)?;
        if decoded.is_empty()
            || decoded == "."
            || decoded == ".."
            || decoded.contains('/')
            || decoded.contains('\\')
            || decoded.contains('\0')
        {
            return Err(StatusCode::BAD_REQUEST);
        }
        let mut components = Path::new(&decoded).components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(_)), None) => segments.push(decoded),
            _ => return Err(StatusCode::BAD_REQUEST),
        }
    }

    if segments.is_empty() {
        Ok("index.html".to_string())
    } else {
        Ok(segments.join("/"))
    }
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            let high = hex_digit(bytes[index + 1])?;
            let low = hex_digit(bytes[index + 2])?;
            output.push((high << 4) | low);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).ok()
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn is_asset_like_path(relative_path: &str) -> bool {
    if relative_path == "assets" || relative_path.starts_with("assets/") {
        return true;
    }
    let Some(ext) = Path::new(relative_path)
        .extension()
        .and_then(|value| value.to_str())
    else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "js" | "mjs"
            | "css"
            | "map"
            | "svg"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "ico"
            | "woff"
            | "woff2"
            | "ttf"
            | "otf"
            | "json"
            | "txt"
            | "xml"
            | "wasm"
    )
}

fn cache_control_for_path(relative_path: &str) -> HeaderValue {
    if relative_path == "index.html" {
        CACHE_NO_CACHE
    } else if relative_path.starts_with("assets/") {
        CACHE_IMMUTABLE
    } else {
        CACHE_STATIC
    }
}

fn content_type_for_path(relative_path: &str) -> &'static str {
    let Some(ext) = Path::new(relative_path)
        .extension()
        .and_then(|value| value.to_str())
    else {
        return "application/octet-stream";
    };
    match ext.to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "txt" => "text/plain; charset=utf-8",
        "xml" => "application/xml; charset=utf-8",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_valid_paths_and_rejects_traversal() {
        assert_eq!(normalize_request_path("/").unwrap(), "index.html");
        assert_eq!(normalize_request_path("").unwrap(), "index.html");
        assert_eq!(
            normalize_request_path("/assets/index-abc.js").unwrap(),
            "assets/index-abc.js"
        );
        assert_eq!(
            normalize_request_path("/settings/controls/").unwrap(),
            "settings/controls"
        );
        assert_eq!(
            normalize_request_path("/../Cargo.toml").unwrap_err(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            normalize_request_path("/%2e%2e/Cargo.toml").unwrap_err(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            normalize_request_path("/assets/foo%5cbar.js").unwrap_err(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            normalize_request_path("/assets/foo%2fbar.js").unwrap_err(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            normalize_request_path("/assets/foo%00.js").unwrap_err(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            normalize_request_path("/assets/%ZZ").unwrap_err(),
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn distinguishes_static_assets_from_spa_routes() {
        assert!(is_asset_like_path("assets/app-123.js"));
        assert!(is_asset_like_path("assets"));
        assert!(is_asset_like_path("favicon.ico"));
        assert!(is_asset_like_path("openapc-logo.svg"));
        assert!(!is_asset_like_path("index.html"));
        assert!(!is_asset_like_path("controls"));
        assert!(!is_asset_like_path("settings/controls"));
    }

    #[test]
    fn maps_expected_content_types_and_cache_headers() {
        assert_eq!(
            content_type_for_path("index.html"),
            "text/html; charset=utf-8"
        );
        assert_eq!(
            content_type_for_path("assets/app.js"),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(
            content_type_for_path("assets/app.css"),
            "text/css; charset=utf-8"
        );
        assert_eq!(content_type_for_path("openapc-logo.svg"), "image/svg+xml");
        assert_eq!(cache_control_for_path("index.html"), CACHE_NO_CACHE);
        assert_eq!(cache_control_for_path("assets/app.js"), CACHE_IMMUTABLE);
        assert_eq!(cache_control_for_path("openapc-logo.svg"), CACHE_STATIC);
    }
}
