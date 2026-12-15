use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Extension, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::agent::{
    HistorySnapshot, RuntimeCalibrationStatusKind, SharedRuntimeCalibrationStatus,
    SharedShutdownStatus, ShutdownStatusKind,
};
use crate::config::{AgentConfig, UpsDriverKind};
use crate::events::{Event, EventKind};
use crate::powerchute;

use super::{
    log_api_event, open_powerchute_driver, record_audit_event, require_api_writes,
    run_powerchute_blocking, ApiError, ApiState, AuthenticatedKey,
};

pub(super) async fn snapshot(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<SnapshotResponse>, ApiError> {
    if state.shared_state.latest_snapshot().is_none() {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "UPS snapshot is not available yet",
        ));
    }

    if state.shared_state.runtime_calibration_status().kind == RuntimeCalibrationStatusKind::Running
    {
        let state_clone = state.clone();
        let _ = tokio::task::spawn_blocking(move || {
            refresh_runtime_calibration_status(&state_clone);
        })
        .await;
    }

    build_snapshot_response(&state).map(Json).ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "UPS snapshot is not available yet",
        )
    })
}

pub(super) fn build_snapshot_response(state: &ApiState) -> Option<SnapshotResponse> {
    let latest = state.shared_state.latest_snapshot()?;
    Some(SnapshotResponse {
        driver: latest.driver_name,
        timestamp_secs: latest.timestamp_secs,
        snapshot: latest.snapshot,
        shutdown_status: ShutdownStatusResponse::from_shared(state.shared_state.shutdown_status()),
        runtime_calibration_status: RuntimeCalibrationStatusResponse::from_shared(
            state.shared_state.runtime_calibration_status(),
        ),
    })
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct HistoryQuery {
    pub(super) since_secs: Option<u64>,
    pub(super) limit: Option<usize>,
}

pub(super) async fn history(
    State(state): State<Arc<ApiState>>,
    Query(query): Query<HistoryQuery>,
) -> Json<HistoryResponse> {
    let mut history = state.shared_state.history_since(query.since_secs);
    if let Some(limit) = query.limit {
        let clamped = limit.min(100_000);
        if history.len() > clamped {
            let excess = history.len() - clamped;
            history.drain(..excess);
        }
    }
    Json(HistoryResponse {
        points: history
            .into_iter()
            .map(HistoryPoint::from_snapshot)
            .collect(),
    })
}

pub(super) async fn create_energy_reset(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
) -> Result<Json<EnergyResetResponse>, ApiError> {
    require_api_writes(&state.config(), &key)?;
    let energy_kwh = state.shared_state.reset_energy();
    record_audit_event(&state, &key, "reset accumulated energy counter");
    Ok(Json(EnergyResetResponse { energy_kwh }))
}
pub(super) async fn shutdown_target(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<ShutdownTargetResponse>, ApiError> {
    let response = run_powerchute_blocking(state, |_state, driver| {
        let (collection, usage_code) = driver
            .powerchute_shutdown_target()
            .map_err(ApiError::from_app_error)?;
        let target = powerchute::HidPath {
            collection,
            usage_code,
        };
        let current = driver.read_hid_path(collection, usage_code).ok();

        Ok(ShutdownTargetResponse {
            target: target.display(),
            current,
        })
    })
    .await?;

    Ok(Json(response))
}

pub(super) async fn create_output_shutdown(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
    Json(body): Json<OutputShutdownRequest>,
) -> Result<Json<OutputShutdownResponse>, ApiError> {
    require_api_power_off(&state.config(), &key)?;
    if body.seconds < 0 {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "seconds must be non-negative",
        ));
    }

    let delay_secs = body.seconds;
    let response = run_powerchute_blocking(state.clone(), move |_state, driver| {
        let ((collection, usage_code), written) = driver
            .execute_powerchute_shutdown_after_delay(u64::from(delay_secs as u32))
            .map_err(control_command_error)?;
        let target = powerchute::HidPath {
            collection,
            usage_code,
        };
        let current = driver.read_hid_path(collection, usage_code).ok();

        Ok(OutputShutdownResponse {
            target: target.display(),
            delay_secs,
            written,
            current,
        })
    })
    .await?;

    record_audit_event(
        &state,
        &key,
        format!(
            "scheduled UPS output shutdown delay={}s (target={})",
            delay_secs, response.target
        ),
    );

    Ok(Json(response))
}

pub(super) async fn create_self_test(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
) -> Result<Json<TestCommandResponse>, ApiError> {
    let response = run_test_command(&state, &key, 1, "self-test").await?;
    record_audit_event(&state, &key, "initiated UPS self-test");
    Ok(Json(response))
}

pub(super) async fn create_runtime_calibration(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
) -> Result<Json<TestCommandResponse>, ApiError> {
    let response = run_test_command(&state, &key, 2, "runtime-calibration").await?;
    let current = response.current;
    set_runtime_calibration_running(&state, current);
    spawn_runtime_calibration_watcher(state.clone());
    record_audit_event(&state, &key, "initiated UPS runtime calibration");
    Ok(Json(response))
}

pub(super) async fn abort_runtime_calibration(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
) -> Result<Json<TestCommandResponse>, ApiError> {
    require_api_writes(&state.config(), &key)?;
    let target = powerchute::HID_PATH_TEST;
    let current = run_powerchute_blocking(state.clone(), move |_state, driver| {
        driver
            .write_hid_path(target.collection, target.usage_code, 0)
            .map_err(control_command_error)?;
        driver
            .write_hid_path(target.collection, target.usage_code, 3)
            .map_err(control_command_error)?;
        Ok(driver
            .read_hid_path(target.collection, target.usage_code)
            .ok())
    })
    .await?;

    set_runtime_calibration_terminal(
        &state,
        RuntimeCalibrationStatusKind::Aborted,
        current,
        "UPS runtime calibration was aborted",
        EventKind::RuntimeCalibrationAborted,
    );
    record_audit_event(&state, &key, "aborted UPS runtime calibration");

    Ok(Json(TestCommandResponse {
        command: "abort-runtime-calibration".to_string(),
        target: target.display(),
        written: 3,
        current,
        status: test_command_status(current),
    }))
}

async fn run_test_command(
    state: &Arc<ApiState>,
    key: &AuthenticatedKey,
    command_value: i32,
    command: &str,
) -> Result<TestCommandResponse, ApiError> {
    require_api_writes(&state.config(), key)?;
    let target = powerchute::HID_PATH_TEST;
    run_powerchute_blocking(state.clone(), move |_state, driver| {
        driver
            .write_hid_path(target.collection, target.usage_code, 0)
            .map_err(control_command_error)
    })
    .await?;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let current = run_powerchute_blocking(state.clone(), move |_state, driver| {
        driver
            .write_hid_path(target.collection, target.usage_code, command_value)
            .map_err(control_command_error)?;
        Ok(driver
            .read_hid_path(target.collection, target.usage_code)
            .ok())
    })
    .await?;

    Ok(TestCommandResponse {
        command: command.to_string(),
        target: target.display(),
        written: command_value,
        current,
        status: test_command_status(current),
    })
}

fn test_command_status(current: Option<i32>) -> String {
    current
        .map(powerchute::describe_test_status)
        .unwrap_or_else(|| "command-written; status-read-unavailable".to_string())
}

struct CalibrationWatcherGuard(Arc<ApiState>);

impl Drop for CalibrationWatcherGuard {
    fn drop(&mut self) {
        self.0.shared_state.release_calibration_watcher();
    }
}

fn spawn_runtime_calibration_watcher(state: Arc<ApiState>) {
    if !state.shared_state.try_claim_calibration_watcher() {
        return;
    }

    tokio::spawn(async move {
        let _guard = CalibrationWatcherGuard(state.clone());
        loop {
            if state.shared_state.runtime_calibration_status().kind
                != RuntimeCalibrationStatusKind::Running
            {
                break;
            }
            let poll_secs = state.config().poll_interval_secs.max(1);
            tokio::time::sleep(Duration::from_secs(poll_secs)).await;
            if state.shared_state.runtime_calibration_status().kind
                != RuntimeCalibrationStatusKind::Running
            {
                break;
            }
            let state_clone = state.clone();
            let _ = tokio::task::spawn_blocking(move || {
                refresh_runtime_calibration_status(&state_clone);
            })
            .await;
        }
    });
}

fn refresh_runtime_calibration_status(state: &ApiState) {
    let config = state.config();
    if config.ups_driver != UpsDriverKind::Usb {
        return;
    }
    let _hw_guard = state.shared_state.lock_hardware();
    let Ok(driver) = open_powerchute_driver(&config) else {
        return;
    };
    let target = powerchute::HID_PATH_TEST;
    let Ok(value) = driver.read_hid_path(target.collection, target.usage_code) else {
        return;
    };
    drop(_hw_guard);

    update_runtime_calibration_from_ups(state, value);
}

fn update_runtime_calibration_from_ups(state: &ApiState, value: i32) {
    let observed = powerchute::classify_runtime_calibration_status(value);
    let previous = state.shared_state.runtime_calibration_status();
    let now = now_secs();
    let status = Some(powerchute::describe_test_status(value));

    match observed {
        powerchute::RuntimeCalibrationTestState::Running => {
            let started_at_secs = previous.started_at_secs.unwrap_or(now);
            let was_running = previous.kind == RuntimeCalibrationStatusKind::Running;
            if was_running && previous.status_value == Some(value) {
                return;
            }
            state
                .shared_state
                .set_runtime_calibration_status(SharedRuntimeCalibrationStatus {
                    kind: RuntimeCalibrationStatusKind::Running,
                    started_at_secs: Some(started_at_secs),
                    finished_at_secs: None,
                    updated_at_secs: Some(now),
                    status_value: Some(value),
                    status,
                });
            if !was_running {
                log_api_event(
                    state,
                    Event::new(
                        EventKind::RuntimeCalibrationStarted,
                        "UPS runtime calibration started",
                    ),
                );
            }
        }
        powerchute::RuntimeCalibrationTestState::Finished => {
            if previous.kind == RuntimeCalibrationStatusKind::Running {
                set_runtime_calibration_terminal(
                    state,
                    RuntimeCalibrationStatusKind::Finished,
                    Some(value),
                    "UPS runtime calibration finished",
                    EventKind::RuntimeCalibrationFinished,
                );
            } else {
                state
                    .shared_state
                    .set_runtime_calibration_status(SharedRuntimeCalibrationStatus {
                        kind: RuntimeCalibrationStatusKind::Finished,
                        started_at_secs: previous.started_at_secs,
                        finished_at_secs: previous.finished_at_secs.or(Some(now)),
                        updated_at_secs: Some(now),
                        status_value: Some(value),
                        status,
                    });
            }
        }
        powerchute::RuntimeCalibrationTestState::Aborted => {
            if previous.kind == RuntimeCalibrationStatusKind::Running {
                set_runtime_calibration_terminal(
                    state,
                    RuntimeCalibrationStatusKind::Aborted,
                    Some(value),
                    "UPS runtime calibration was aborted",
                    EventKind::RuntimeCalibrationAborted,
                );
            } else {
                state
                    .shared_state
                    .set_runtime_calibration_status(SharedRuntimeCalibrationStatus {
                        kind: RuntimeCalibrationStatusKind::Aborted,
                        started_at_secs: previous.started_at_secs,
                        finished_at_secs: previous.finished_at_secs.or(Some(now)),
                        updated_at_secs: Some(now),
                        status_value: Some(value),
                        status,
                    });
            }
        }
        powerchute::RuntimeCalibrationTestState::Failed => {
            if previous.kind == RuntimeCalibrationStatusKind::Running {
                set_runtime_calibration_terminal(
                    state,
                    RuntimeCalibrationStatusKind::Failed,
                    Some(value),
                    "UPS runtime calibration failed",
                    EventKind::RuntimeCalibrationFailed,
                );
            } else {
                state
                    .shared_state
                    .set_runtime_calibration_status(SharedRuntimeCalibrationStatus {
                        kind: RuntimeCalibrationStatusKind::Failed,
                        started_at_secs: previous.started_at_secs,
                        finished_at_secs: previous.finished_at_secs.or(Some(now)),
                        updated_at_secs: Some(now),
                        status_value: Some(value),
                        status,
                    });
            }
        }
        powerchute::RuntimeCalibrationTestState::Idle => {
            if previous.kind == RuntimeCalibrationStatusKind::Running {
                set_runtime_calibration_terminal(
                    state,
                    RuntimeCalibrationStatusKind::Finished,
                    Some(value),
                    "UPS runtime calibration finished",
                    EventKind::RuntimeCalibrationFinished,
                );
            } else if previous.kind == RuntimeCalibrationStatusKind::Idle {
                state
                    .shared_state
                    .set_runtime_calibration_status(SharedRuntimeCalibrationStatus {
                        kind: RuntimeCalibrationStatusKind::Idle,
                        started_at_secs: None,
                        finished_at_secs: None,
                        updated_at_secs: Some(now),
                        status_value: Some(value),
                        status,
                    });
            }
        }
        powerchute::RuntimeCalibrationTestState::Unknown => {
            state
                .shared_state
                .set_runtime_calibration_status(SharedRuntimeCalibrationStatus {
                    kind: previous.kind,
                    started_at_secs: previous.started_at_secs,
                    finished_at_secs: previous.finished_at_secs,
                    updated_at_secs: Some(now),
                    status_value: Some(value),
                    status,
                });
        }
    }
}

fn set_runtime_calibration_running(state: &ApiState, current: Option<i32>) {
    let now = now_secs();
    state
        .shared_state
        .set_runtime_calibration_status(SharedRuntimeCalibrationStatus {
            kind: RuntimeCalibrationStatusKind::Running,
            started_at_secs: Some(now),
            finished_at_secs: None,
            updated_at_secs: Some(now),
            status_value: current,
            status: current.map(powerchute::describe_test_status),
        });
    log_api_event(
        state,
        Event::new(
            EventKind::RuntimeCalibrationStarted,
            "UPS runtime calibration started",
        ),
    );
}

fn set_runtime_calibration_terminal(
    state: &ApiState,
    kind: RuntimeCalibrationStatusKind,
    current: Option<i32>,
    message: &'static str,
    event_kind: EventKind,
) {
    let previous = state.shared_state.runtime_calibration_status();
    let now = now_secs();
    state
        .shared_state
        .set_runtime_calibration_status(SharedRuntimeCalibrationStatus {
            kind,
            started_at_secs: previous.started_at_secs,
            finished_at_secs: Some(now),
            updated_at_secs: Some(now),
            status_value: current,
            status: current.map(powerchute::describe_test_status),
        });
    log_api_event(state, Event::new(event_kind, message));
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn control_command_error(err: Box<dyn std::error::Error + Send + Sync>) -> ApiError {
    let message = err.to_string();
    let status =
        if message.contains("is not available") || message.contains("no PowerChute-compatible") {
            StatusCode::NOT_FOUND
        } else if message.contains("Permission denied") || message.contains("permission denied") {
            StatusCode::FORBIDDEN
        } else {
            StatusCode::BAD_GATEWAY
        };
    ApiError::new(status, message)
}

pub(super) fn require_api_power_off(
    config: &AgentConfig,
    key: &AuthenticatedKey,
) -> Result<(), ApiError> {
    if !key.access.allows_power_off() {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            format!("API key {} does not allow UPS output shutdown", key.name),
        ));
    }
    if config.web_allow_power_off {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "UPS output shutdown is disabled for the API; set web.allow_power_off = true to enable this endpoint",
        ))
    }
}

#[derive(Debug, Serialize)]
pub(super) struct ShutdownTargetResponse {
    target: String,
    current: Option<i32>,
}

#[derive(Debug, Deserialize)]
pub(super) struct OutputShutdownRequest {
    seconds: i32,
}

#[derive(Debug, Serialize)]
pub(super) struct OutputShutdownResponse {
    target: String,
    delay_secs: i32,
    written: i32,
    current: Option<i32>,
}

#[derive(Debug, Serialize)]
pub(super) struct TestCommandResponse {
    command: String,
    target: String,
    written: i32,
    current: Option<i32>,
    status: String,
}

#[derive(Debug, Serialize)]
pub(super) struct SnapshotResponse {
    driver: String,
    timestamp_secs: u64,
    snapshot: crate::ups::UpsSnapshot,
    shutdown_status: ShutdownStatusResponse,
    runtime_calibration_status: RuntimeCalibrationStatusResponse,
}

#[derive(Debug, Serialize)]
pub(super) struct HistoryResponse {
    pub(super) points: Vec<HistoryPoint>,
}

#[derive(Debug, Serialize)]
pub(super) struct HistoryPoint {
    timestamp_secs: u64,
    battery_capacity_percent: Option<u8>,
    runtime_remaining_secs: Option<u64>,
    load_percent: Option<u8>,
    line_state: crate::ups::LineState,
}

impl HistoryPoint {
    pub(super) fn from_snapshot(point: HistorySnapshot) -> Self {
        Self {
            timestamp_secs: point.timestamp_secs,
            battery_capacity_percent: point.battery_capacity_percent,
            runtime_remaining_secs: point.runtime_remaining_secs,
            load_percent: point.load_percent,
            line_state: point.line_state,
        }
    }
}

#[derive(Debug, Serialize)]
struct ShutdownStatusResponse {
    kind: &'static str,
    scheduled_at_secs: Option<u64>,
    due_at_secs: Option<u64>,
    total_delay_secs: Option<u64>,
}

impl ShutdownStatusResponse {
    fn from_shared(status: SharedShutdownStatus) -> Self {
        Self {
            kind: match status.kind {
                ShutdownStatusKind::Idle => "idle",
                ShutdownStatusKind::Pending => "pending",
                ShutdownStatusKind::Started => "started",
            },
            scheduled_at_secs: status.scheduled_at_secs,
            due_at_secs: status.due_at_secs,
            total_delay_secs: status.total_delay_secs,
        }
    }
}

#[derive(Debug, Serialize)]
struct RuntimeCalibrationStatusResponse {
    kind: &'static str,
    started_at_secs: Option<u64>,
    finished_at_secs: Option<u64>,
    updated_at_secs: Option<u64>,
    status_value: Option<i32>,
    status: Option<String>,
}

impl RuntimeCalibrationStatusResponse {
    fn from_shared(status: SharedRuntimeCalibrationStatus) -> Self {
        Self {
            kind: match status.kind {
                RuntimeCalibrationStatusKind::Idle => "idle",
                RuntimeCalibrationStatusKind::Running => "running",
                RuntimeCalibrationStatusKind::Finished => "finished",
                RuntimeCalibrationStatusKind::Aborted => "aborted",
                RuntimeCalibrationStatusKind::Failed => "failed",
            },
            started_at_secs: status.started_at_secs,
            finished_at_secs: status.finished_at_secs,
            updated_at_secs: status.updated_at_secs,
            status_value: status.status_value,
            status: status.status,
        }
    }
}

#[derive(Debug, Serialize)]
pub(super) struct EnergyResetResponse {
    pub(super) energy_kwh: f64,
}
