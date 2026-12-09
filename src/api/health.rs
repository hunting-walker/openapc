use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::State;
use axum::Json;
use serde::Serialize;

use super::ApiState;

pub(super) async fn health(State(state): State<Arc<ApiState>>) -> Json<HealthResponse> {
    Json(build_health_response(&state))
}

pub(super) fn build_health_response(state: &ApiState) -> HealthResponse {
    let latest = state.shared_state.latest_snapshot();
    let now_secs = unix_now_secs();
    let stale_after_secs = state.config().poll_interval_secs.saturating_mul(3).max(15);
    let status = classify_health(latest.as_ref(), now_secs, stale_after_secs);
    HealthResponse {
        service: "openapc".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        api_version: "v1".to_string(),
        status: status.to_string(),
        driver: latest.as_ref().map(|snapshot| snapshot.driver_name.clone()),
        line_state: latest
            .as_ref()
            .map(|snapshot| snapshot.snapshot.line_state.to_string()),
        latest_snapshot_timestamp_secs: latest.as_ref().map(|snapshot| snapshot.timestamp_secs),
        last_successful_snapshot_timestamp_secs: state
            .shared_state
            .last_successful_snapshot_timestamp_secs(),
        snapshot_age_secs: latest
            .as_ref()
            .map(|snapshot| now_secs.saturating_sub(snapshot.timestamp_secs)),
        stale_after_secs,
        device_conflicts: state.shared_state.device_conflicts(),
    }
}

pub(super) fn classify_health(
    latest: Option<&crate::agent::LatestSnapshot>,
    now_secs: u64,
    stale_after_secs: u64,
) -> &'static str {
    let Some(latest) = latest else {
        return "starting";
    };
    if now_secs.saturating_sub(latest.timestamp_secs) > stale_after_secs {
        return "stale";
    }
    if latest.snapshot.line_state == crate::ups::LineState::Unknown {
        return "degraded";
    }
    "healthy"
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Serialize)]
pub(super) struct HealthResponse {
    pub(super) service: String,
    pub(super) version: String,
    pub(super) api_version: String,
    pub(super) status: String,
    pub(super) driver: Option<String>,
    pub(super) line_state: Option<String>,
    pub(super) latest_snapshot_timestamp_secs: Option<u64>,
    pub(super) last_successful_snapshot_timestamp_secs: Option<u64>,
    pub(super) snapshot_age_secs: Option<u64>,
    pub(super) stale_after_secs: u64,
    pub(super) device_conflicts: Vec<crate::ups::DeviceConflictProcess>,
}
