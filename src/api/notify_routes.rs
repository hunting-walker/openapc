use std::sync::Arc;

use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::notify::{send_test_notifications, ChannelDeliveryResult};

use super::{require_api_writes, ApiError, ApiState, AuthenticatedKey};

#[derive(Debug, Default, Deserialize)]
pub(super) struct NotifyTestRequest {
    channel: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct NotifyTestResponse {
    results: Vec<ChannelDeliveryResult>,
}

pub(super) async fn send_test_notification(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
    body: Option<Json<NotifyTestRequest>>,
) -> Result<Json<NotifyTestResponse>, ApiError> {
    let config = state.config();
    require_api_writes(&config, &key)?;

    let channel = body.and_then(|Json(request)| request.channel);
    let snapshot = state
        .shared_state
        .latest_snapshot()
        .map(|latest| latest.snapshot);

    let results = tokio::task::spawn_blocking(move || {
        send_test_notifications(&config, channel.as_deref(), snapshot.as_ref())
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("notification test task failed: {err}"),
        )
    })?
    .map_err(|err| {
        let message = err.to_string();
        if message.contains("unknown notification channel") {
            ApiError::new(StatusCode::NOT_FOUND, message)
        } else if message.contains("no enabled external notification channels") {
            ApiError::new(StatusCode::BAD_REQUEST, message)
        } else {
            ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, message)
        }
    })?;

    Ok(Json(NotifyTestResponse { results }))
}
