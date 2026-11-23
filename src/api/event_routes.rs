use std::sync::Arc;

use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};

use super::{require_api_writes, ApiError, ApiState, AuthenticatedKey};

pub(super) async fn list_events(
    State(state): State<Arc<ApiState>>,
    Query(query): Query<EventsQuery>,
) -> Json<EventsResponse> {
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let history = state.shared_state.event_history();
    let events = history
        .recent(500)
        .into_iter()
        .filter(|event| event_matches_query(event, &query))
        .collect::<Vec<_>>();
    let start = events.len().saturating_sub(limit);
    Json(EventsResponse {
        events: events[start..]
            .iter()
            .map(|event| EventResponse::from_event(event, history.is_read(event)))
            .collect(),
    })
}

pub(super) async fn update_event_read(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
    Path(id): Path<String>,
    Json(body): Json<EventReadRequest>,
) -> Result<Json<EventActionResponse>, ApiError> {
    require_api_writes(&state.config(), &key)?;
    let history = state.shared_state.event_history();
    let updated = if let Some(path) = &state.config().event_log {
        history
            .set_read_and_write_to_file(&id, body.read, path)
            .map_err(|err| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("failed to persist event read state: {err}"),
                )
            })?
    } else {
        history.set_read(&id, body.read)
    };
    if !updated {
        return Err(event_not_found(&id));
    }

    Ok(Json(EventActionResponse {
        id: Some(id),
        read: Some(body.read),
        deleted: None,
        count: None,
    }))
}

pub(super) async fn mark_all_events_read(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
) -> Result<Json<EventActionResponse>, ApiError> {
    require_api_writes(&state.config(), &key)?;
    let history = state.shared_state.event_history();
    let count = if let Some(path) = &state.config().event_log {
        history
            .mark_all_read_and_write_to_file(path)
            .map_err(|err| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("failed to persist event read state: {err}"),
                )
            })?
    } else {
        history.mark_all_read()
    };
    Ok(Json(EventActionResponse {
        id: None,
        read: Some(true),
        deleted: None,
        count: Some(count),
    }))
}

pub(super) async fn delete_event(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
    Path(id): Path<String>,
) -> Result<Json<EventActionResponse>, ApiError> {
    require_api_writes(&state.config(), &key)?;
    let history = state.shared_state.event_history();
    if let Some(path) = &state.config().event_log {
        if !history.delete_and_write_to_file(&id, path).map_err(|err| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to rewrite event log {}: {err}", path.display()),
            )
        })? {
            return Err(event_not_found(&id));
        }
    } else if !history.delete(&id) {
        return Err(event_not_found(&id));
    }

    Ok(Json(EventActionResponse {
        id: Some(id),
        read: None,
        deleted: Some(true),
        count: None,
    }))
}

pub(super) async fn delete_all_events(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
) -> Result<Json<EventActionResponse>, ApiError> {
    require_api_writes(&state.config(), &key)?;
    let history = state.shared_state.event_history();
    let count = if let Some(path) = &state.config().event_log {
        history.clear_and_write_to_file(path).map_err(|err| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to rewrite event log {}: {err}", path.display()),
            )
        })?
    } else {
        history.clear()
    };

    Ok(Json(EventActionResponse {
        id: None,
        read: None,
        deleted: Some(true),
        count: Some(count),
    }))
}

fn event_not_found(id: &str) -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, format!("unknown event: {id}"))
}

fn event_matches_query(event: &crate::events::Event, query: &EventsQuery) -> bool {
    if let Some(since_secs) = query.since_secs {
        if event.timestamp_secs < since_secs {
            return false;
        }
    }
    if let Some(until_secs) = query.until_secs {
        if event.timestamp_secs > until_secs {
            return false;
        }
    }
    if let Some(kind) = query.kind.as_deref() {
        if event.kind.to_string() != kind {
            return false;
        }
    }
    if let Some(severity) = query.severity.as_deref() {
        if event.kind.severity() != severity {
            return false;
        }
    }
    true
}

#[derive(Debug, Deserialize)]
pub(super) struct EventsQuery {
    pub(super) limit: Option<usize>,
    pub(super) since_secs: Option<u64>,
    pub(super) until_secs: Option<u64>,
    pub(super) kind: Option<String>,
    pub(super) severity: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct EventsResponse {
    pub(super) events: Vec<EventResponse>,
}

#[derive(Debug, Serialize)]
pub(super) struct EventResponse {
    pub(super) id: String,
    pub(super) read: bool,
    pub(super) timestamp_secs: u64,
    pub(super) kind: String,
    pub(super) severity: String,
    pub(super) message: String,
}

impl EventResponse {
    pub(super) fn from_event(event: &crate::events::Event, read: bool) -> Self {
        Self {
            id: event.id(),
            read,
            timestamp_secs: event.timestamp_secs,
            kind: event.kind.to_string(),
            severity: event.kind.severity().to_string(),
            message: event.message.clone(),
        }
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct EventReadRequest {
    pub(super) read: bool,
}

#[derive(Debug, Serialize)]
pub(super) struct EventActionResponse {
    pub(super) id: Option<String>,
    pub(super) read: Option<bool>,
    pub(super) deleted: Option<bool>,
    pub(super) count: Option<usize>,
}
