use std::fs;
use std::net::{SocketAddr, TcpListener};
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Path, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Deserializer, Serialize};

use crate::agent::{
    RuntimeCalibrationStatusKind, SharedAgentState, SharedRuntimeCalibrationStatus,
    SharedShutdownStatus, ShutdownStatusKind,
};
use crate::config::AgentConfig;
use crate::events::{Event, EventKind};
use crate::{app_error, powerchute, AppResult};

static CONFIG_WRITE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone)]
struct ApiState {
    config_path: Option<PathBuf>,
    shared_state: SharedAgentState,
    token: Arc<str>,
}

impl ApiState {
    fn config(&self) -> AgentConfig {
        self.shared_state.config()
    }
}

pub fn spawn_api_server(
    config: &AgentConfig,
    config_path: Option<PathBuf>,
    shared_state: SharedAgentState,
) -> AppResult<Option<SocketAddr>> {
    if !config.web_enabled {
        return Ok(None);
    }

    let token = load_api_token(config)?;
    let addr = config.web_bind.parse::<SocketAddr>()?;
    let listener = TcpListener::bind(addr)?;
    listener.set_nonblocking(true)?;
    let local_addr = listener.local_addr()?;

    let state = Arc::new(ApiState {
        config_path,
        shared_state,
        token: Arc::from(token),
    });

    let _handle = thread::Builder::new()
        .name("openapc-api".to_string())
        .spawn(move || run_api_thread(listener, state))?;

    Ok(Some(local_addr))
}

fn run_api_thread(listener: TcpListener, state: Arc<ApiState>) {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("openapc-api: failed to create tokio runtime: {err}");
            return;
        }
    };

    runtime.block_on(async move {
        let listener = match tokio::net::TcpListener::from_std(listener) {
            Ok(listener) => listener,
            Err(err) => {
                eprintln!("openapc-api: failed to adopt TCP listener: {err}");
                return;
            }
        };

        if let Err(err) = axum::serve(listener, api_router(state)).await {
            eprintln!("openapc-api: server stopped: {err}");
        }
    });
}

fn api_router(state: Arc<ApiState>) -> Router {
    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/config", get(config))
        .route(
            "/api/v1/config/general-settings",
            get(list_general_config_settings),
        )
        .route(
            "/api/v1/config/general-settings/{name}",
            get(read_general_config_setting).put(write_general_config_setting),
        )
        .route("/api/v1/events", get(list_events).delete(delete_all_events))
        .route("/api/v1/events/read", post(mark_all_events_read))
        .route(
            "/api/v1/events/{id}",
            delete(delete_event).put(update_event_read),
        )
        .route("/api/v1/ups/snapshot", get(snapshot))
        .route("/api/v1/ups/history", get(history))
        .route("/api/v1/ups/energy-resets", post(create_energy_reset))
        .route("/api/v1/powerchute/settings", get(list_settings))
        .route(
            "/api/v1/powerchute/settings/{name}",
            get(read_setting).put(write_setting),
        )
        .route("/api/v1/ups/shutdown-target", get(shutdown_target))
        .route("/api/v1/ups/output-shutdowns", post(create_output_shutdown))
        .route("/api/v1/ups/self-tests", post(create_self_test))
        .route(
            "/api/v1/ups/runtime-calibrations",
            post(create_runtime_calibration),
        )
        .route(
            "/api/v1/ups/runtime-calibrations/current",
            delete(abort_runtime_calibration),
        )
        .layer(middleware::from_fn_with_state(
            state.clone(),
            require_bearer_token,
        ))
        .with_state(state)
}

async fn require_bearer_token(
    State(state): State<Arc<ApiState>>,
    request: Request,
    next: Next,
) -> Response {
    let authorized = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(|token| token == state.token.as_ref())
        .unwrap_or(false);

    if authorized {
        next.run(request).await
    } else {
        ApiError::new(StatusCode::UNAUTHORIZED, "missing or invalid bearer token").into_response()
    }
}

async fn health(State(state): State<Arc<ApiState>>) -> Json<HealthResponse> {
    let latest = state.shared_state.latest_snapshot();
    let now_secs = unix_now_secs();
    let stale_after_secs = state.config().poll_interval_secs.saturating_mul(3).max(15);
    let status = classify_health(latest.as_ref(), now_secs, stale_after_secs);
    Json(HealthResponse {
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
    })
}

fn classify_health(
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

async fn config(State(state): State<Arc<ApiState>>) -> Json<ConfigResponse> {
    Json(ConfigResponse::from_config(&state.config()))
}

async fn list_general_config_settings(
    State(state): State<Arc<ApiState>>,
) -> Json<GeneralConfigSettingsResponse> {
    let config = state.config();
    Json(GeneralConfigSettingsResponse {
        settings: GENERAL_CONFIG_SETTINGS
            .iter()
            .map(|setting| general_config_setting_response(setting, &config))
            .collect(),
    })
}

async fn read_general_config_setting(
    State(state): State<Arc<ApiState>>,
    Path(name): Path<String>,
) -> Result<Json<GeneralConfigSettingResponse>, ApiError> {
    let setting = find_general_config_setting(&name).ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            format!("unknown general OpenAPC setting: {name}"),
        )
    })?;
    Ok(Json(general_config_setting_response(
        setting,
        &state.config(),
    )))
}

async fn write_general_config_setting(
    State(state): State<Arc<ApiState>>,
    Path(name): Path<String>,
    Json(body): Json<WriteSettingRequest>,
) -> Result<Json<GeneralConfigWriteResponse>, ApiError> {
    require_api_writes(&state.config())?;
    let _write_guard = CONFIG_WRITE_LOCK.lock().map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "config write lock is poisoned",
        )
    })?;
    let setting = find_general_config_setting(&name).ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            format!("unknown general OpenAPC setting: {name}"),
        )
    })?;

    let input = body.value.trim();
    let mut next_config = state.config();
    let parsed = apply_general_config_value(setting, &mut next_config, input)
        .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, err))?;
    next_config
        .validate()
        .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, err.to_string()))?;

    if let Some(path) = &state.config_path {
        write_general_config_value(path, setting, &parsed)
            .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    }

    state
        .shared_state
        .replace_config(next_config)
        .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;

    Ok(Json(GeneralConfigWriteResponse {
        name: setting.name.to_string(),
        input: body.value,
        value: parsed.value,
        decoded: parsed.decoded,
        persisted: state.config_path.is_some(),
    }))
}

async fn list_events(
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
            .cloned()
            .map(|event| EventResponse {
                id: event.id(),
                read: history.is_read(&event),
                timestamp_secs: event.timestamp_secs,
                kind: event.kind.to_string(),
                severity: event.kind.severity().to_string(),
                message: event.message,
            })
            .collect(),
    })
}

async fn update_event_read(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    Json(body): Json<EventReadRequest>,
) -> Result<Json<EventActionResponse>, ApiError> {
    require_api_writes(&state.config())?;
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

async fn mark_all_events_read(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<EventActionResponse>, ApiError> {
    require_api_writes(&state.config())?;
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

async fn delete_event(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
) -> Result<Json<EventActionResponse>, ApiError> {
    require_api_writes(&state.config())?;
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

async fn delete_all_events(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<EventActionResponse>, ApiError> {
    require_api_writes(&state.config())?;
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

async fn snapshot(State(state): State<Arc<ApiState>>) -> Result<Json<SnapshotResponse>, ApiError> {
    let latest = state.shared_state.latest_snapshot().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "UPS snapshot is not available yet",
        )
    })?;

    refresh_runtime_calibration_status(&state);

    Ok(Json(SnapshotResponse {
        driver: latest.driver_name,
        timestamp_secs: latest.timestamp_secs,
        snapshot: latest.snapshot,
        shutdown_status: ShutdownStatusResponse::from_shared(state.shared_state.shutdown_status()),
        runtime_calibration_status: RuntimeCalibrationStatusResponse::from_shared(
            state.shared_state.runtime_calibration_status(),
        ),
    }))
}

async fn history(State(state): State<Arc<ApiState>>) -> Json<HistoryResponse> {
    let history = state.shared_state.history();
    Json(HistoryResponse {
        points: history
            .iter()
            .map(|h| HistoryPoint {
                timestamp_secs: h.timestamp_secs,
                battery_capacity_percent: h.battery_capacity_percent,
                runtime_remaining_secs: h.runtime_remaining_secs,
                load_percent: h.load_percent,
                line_state: h.line_state,
            })
            .collect(),
    })
}

async fn create_energy_reset(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<EnergyResetResponse>, ApiError> {
    require_api_writes(&state.config())?;
    Ok(Json(EnergyResetResponse {
        energy_kwh: state.shared_state.reset_energy(),
    }))
}

async fn list_settings(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<SettingsListResponse>, ApiError> {
    let driver = open_powerchute_driver(&state.config()).map_err(ApiError::from_app_error)?;
    let settings = powerchute::POWERCHUTE_USB_USAGES
        .iter()
        .map(|setting| setting_response(&driver, setting))
        .collect();

    Ok(Json(SettingsListResponse { settings }))
}

async fn read_setting(
    State(state): State<Arc<ApiState>>,
    Path(name): Path<String>,
) -> Result<Json<SettingResponse>, ApiError> {
    let setting = powerchute::find_usage_by_name(&name).ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            format!("unknown PowerChute HID setting: {name}"),
        )
    })?;
    let driver = open_powerchute_driver(&state.config()).map_err(ApiError::from_app_error)?;
    let response = setting_response(&driver, setting);
    if response.available {
        Ok(Json(response))
    } else {
        Err(ApiError::new(
            StatusCode::NOT_FOUND,
            response
                .error
                .clone()
                .unwrap_or_else(|| format!("{} is not available", setting.name)),
        ))
    }
}

async fn write_setting(
    State(state): State<Arc<ApiState>>,
    Path(name): Path<String>,
    Json(body): Json<WriteSettingRequest>,
) -> Result<Json<SettingWriteResponse>, ApiError> {
    require_api_writes(&state.config())?;
    let setting = powerchute::find_usage_by_name(&name).ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            format!("unknown PowerChute HID setting: {name}"),
        )
    })?;
    if !powerchute::is_named_write_supported(setting) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            format!(
                "{} is read-only in the PowerChute capability model",
                setting.name
            ),
        ));
    }
    require_general_powerchute_write(setting)?;

    let parsed_value = powerchute::parse_value(setting, &body.value)
        .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, err))?;
    let driver = open_powerchute_driver(&state.config()).map_err(ApiError::from_app_error)?;
    if let Some(range) = setting_range(&driver, setting).map_err(ApiError::from_app_error)? {
        if parsed_value < range.minimum || parsed_value > range.maximum {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!(
                    "{} must be between {} and {}",
                    setting.name, range.minimum, range.maximum
                ),
            ));
        }
    }
    write_powerchute_setting(&driver, setting, parsed_value).map_err(ApiError::from_app_error)?;
    let current = read_powerchute_setting(&driver, setting).map_err(ApiError::from_app_error)?;

    Ok(Json(SettingWriteResponse {
        name: setting.name.to_string(),
        target: setting.path.display(),
        input: body.value,
        written: parsed_value,
        current,
        decoded: powerchute::describe_value(setting, current),
    }))
}

async fn shutdown_target(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<ShutdownTargetResponse>, ApiError> {
    let driver = open_powerchute_driver(&state.config()).map_err(ApiError::from_app_error)?;
    let (collection, usage_code) = driver
        .powerchute_shutdown_target()
        .map_err(ApiError::from_app_error)?;
    let target = powerchute::HidPath {
        collection,
        usage_code,
    };
    let current = driver.read_hid_path(collection, usage_code).ok();

    Ok(Json(ShutdownTargetResponse {
        target: target.display(),
        current,
    }))
}

async fn create_output_shutdown(
    State(state): State<Arc<ApiState>>,
    Json(body): Json<OutputShutdownRequest>,
) -> Result<Json<OutputShutdownResponse>, ApiError> {
    require_api_power_off(&state.config())?;
    if body.seconds < 0 {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "seconds must be non-negative",
        ));
    }

    let driver = open_powerchute_driver(&state.config()).map_err(ApiError::from_app_error)?;
    let (collection, usage_code) = driver
        .powerchute_shutdown_target()
        .map_err(ApiError::from_app_error)?;
    let target = powerchute::HidPath {
        collection,
        usage_code,
    };
    let written = powerchute::shutdown_write_value(target, body.seconds);
    driver
        .write_hid_path(collection, usage_code, written)
        .map_err(control_command_error)?;
    let current = driver.read_hid_path(collection, usage_code).ok();

    Ok(Json(OutputShutdownResponse {
        target: target.display(),
        delay_secs: body.seconds,
        written,
        current,
    }))
}

async fn create_self_test(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<TestCommandResponse>, ApiError> {
    Ok(Json(run_test_command(&state, 1, "self-test").await?))
}

async fn create_runtime_calibration(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<TestCommandResponse>, ApiError> {
    let response = run_test_command(&state, 2, "runtime-calibration").await?;
    let current = response.current;
    set_runtime_calibration_running(&state, current);
    Ok(Json(response))
}

async fn abort_runtime_calibration(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<TestCommandResponse>, ApiError> {
    require_api_writes(&state.config())?;
    let driver = open_powerchute_driver(&state.config()).map_err(ApiError::from_app_error)?;
    let target = powerchute::HID_PATH_TEST;
    driver
        .write_hid_path(target.collection, target.usage_code, 0)
        .map_err(control_command_error)?;
    driver
        .write_hid_path(target.collection, target.usage_code, 3)
        .map_err(control_command_error)?;
    let current = driver
        .read_hid_path(target.collection, target.usage_code)
        .ok();

    set_runtime_calibration_terminal(
        &state,
        RuntimeCalibrationStatusKind::Aborted,
        current,
        "UPS runtime calibration was aborted",
        EventKind::RuntimeCalibrationAborted,
    );

    Ok(Json(TestCommandResponse {
        command: "abort-runtime-calibration".to_string(),
        target: target.display(),
        written: 3,
        current,
        status: test_command_status(current),
    }))
}

async fn run_test_command(
    state: &ApiState,
    command_value: i32,
    command: &str,
) -> Result<TestCommandResponse, ApiError> {
    let config = state.config();
    require_api_writes(&config)?;
    let driver = open_powerchute_driver(&config).map_err(ApiError::from_app_error)?;
    let target = powerchute::HID_PATH_TEST;
    driver
        .write_hid_path(target.collection, target.usage_code, 0)
        .map_err(control_command_error)?;
    tokio::time::sleep(Duration::from_secs(2)).await;
    driver
        .write_hid_path(target.collection, target.usage_code, command_value)
        .map_err(control_command_error)?;
    let current = driver
        .read_hid_path(target.collection, target.usage_code)
        .ok();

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

fn refresh_runtime_calibration_status(state: &ApiState) {
    let config = state.config();
    let Ok(driver) = open_powerchute_driver(&config) else {
        return;
    };
    let target = powerchute::HID_PATH_TEST;
    let Ok(value) = driver.read_hid_path(target.collection, target.usage_code) else {
        return;
    };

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

fn log_api_event(state: &ApiState, event: Event) {
    let history = state.shared_state.event_history();
    let config = state.config();
    let logger = crate::events::EventLogger::new(config.event_log).with_history(history);
    if let Err(err) = logger.log(&event) {
        eprintln!("openapc-api: failed to write event log: {err}");
    }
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

fn setting_response(
    driver: &PowerChuteDriver,
    setting: &'static powerchute::PowerChuteUsage,
) -> SettingResponse {
    let coverage = powerchute::usage_coverage(setting);
    let value_info = powerchute::value_info(setting);
    let range = setting_range(driver, setting).ok().flatten();
    let allowed_values = setting_allowed_values(setting, range);
    match read_powerchute_setting(driver, setting) {
        Ok(value) => SettingResponse {
            name: setting.name.to_string(),
            target: setting.path.display(),
            domain: coverage.domain.to_string(),
            access: coverage.access.to_string(),
            risk: coverage.risk.to_string(),
            openapc: coverage.openapc.to_string(),
            value_kind: value_info.kind.to_string(),
            unit: value_info.unit.map(str::to_string),
            allowed_values: allowed_values.clone(),
            minimum: range.map(|range| range.minimum),
            maximum: range.map(|range| range.maximum),
            step: range.and_then(|range| range.step),
            general_write: is_general_powerchute_write(setting),
            available: true,
            value: Some(value),
            decoded: Some(powerchute::describe_value(setting, value)),
            error: None,
        },
        Err(err) => SettingResponse {
            name: setting.name.to_string(),
            target: setting.path.display(),
            domain: coverage.domain.to_string(),
            access: coverage.access.to_string(),
            risk: coverage.risk.to_string(),
            openapc: coverage.openapc.to_string(),
            value_kind: value_info.kind.to_string(),
            unit: value_info.unit.map(str::to_string),
            allowed_values,
            minimum: range.map(|range| range.minimum),
            maximum: range.map(|range| range.maximum),
            step: range.and_then(|range| range.step),
            general_write: is_general_powerchute_write(setting),
            available: false,
            value: None,
            decoded: None,
            error: Some(err.to_string()),
        },
    }
}

fn setting_allowed_values(
    setting: &'static powerchute::PowerChuteUsage,
    _range: Option<SettingValueRange>,
) -> Option<String> {
    powerchute::describe_allowed_values(setting)
}

#[cfg(target_os = "linux")]
type PowerChuteDriver = crate::linux::HiddevStandardUpsDriver;

#[derive(Debug, Clone, Copy, Serialize)]
struct SettingValueRange {
    minimum: i32,
    maximum: i32,
    step: Option<i32>,
}

#[cfg(target_os = "linux")]
fn open_powerchute_driver(config: &AgentConfig) -> AppResult<PowerChuteDriver> {
    if let Some(path) = &config.usb_hidraw_path {
        if crate::linux::is_hiddev_device_path(path) {
            crate::linux::open_hiddev_standard_ups(path)
        } else {
            Err(app_error(
                "PowerChute HID settings require a hiddev device such as /dev/usb/hiddev0",
            ))
        }
    } else {
        crate::linux::open_first_hiddev_standard_ups()?.ok_or_else(|| {
            app_error("no APC hiddev device found; configure ups.usb_hiddev or usb.hiddev")
        })
    }
}

#[cfg(not(target_os = "linux"))]
struct PowerChuteDriver;

#[cfg(not(target_os = "linux"))]
impl PowerChuteDriver {
    fn powerchute_shutdown_target(&self) -> AppResult<(u32, u32)> {
        Err(app_error(
            "PowerChute HID settings are currently implemented for Linux only",
        ))
    }

    fn read_hid_path(&self, _collection: u32, _usage_code: u32) -> AppResult<i32> {
        Err(app_error(
            "PowerChute HID settings are currently implemented for Linux only",
        ))
    }

    fn write_hid_path(&self, _collection: u32, _usage_code: u32, _value: i32) -> AppResult<()> {
        Err(app_error(
            "PowerChute HID settings are currently implemented for Linux only",
        ))
    }
}

#[cfg(not(target_os = "linux"))]
fn open_powerchute_driver(_config: &AgentConfig) -> AppResult<PowerChuteDriver> {
    Err(app_error(
        "PowerChute HID settings are currently implemented for Linux only",
    ))
}

#[cfg(target_os = "linux")]
fn read_powerchute_setting(
    driver: &PowerChuteDriver,
    setting: &powerchute::PowerChuteUsage,
) -> AppResult<i32> {
    driver.read_hid_path(setting.path.collection, setting.path.usage_code)
}

#[cfg(target_os = "linux")]
fn setting_range(
    driver: &PowerChuteDriver,
    setting: &powerchute::PowerChuteUsage,
) -> AppResult<Option<SettingValueRange>> {
    if let Some(range) = driver.hid_path_range(setting.path.collection, setting.path.usage_code)? {
        if powerchute::is_credible_range(setting, range.minimum, range.maximum) {
            return Ok(Some(SettingValueRange {
                minimum: range.minimum,
                maximum: range.maximum,
                step: None,
            }));
        }
    }

    Ok(
        powerchute::transfer_voltage_fallback_range(setting, nominal_voltage(driver)?).map(
            |range| SettingValueRange {
                minimum: range.minimum,
                maximum: range.maximum,
                step: None,
            },
        ),
    )
}

#[cfg(target_os = "linux")]
fn nominal_voltage(driver: &PowerChuteDriver) -> AppResult<Option<i32>> {
    for setting_name in ["CONFIG_VOLTAGE", "INPUT_VOLTAGE_AC"] {
        let Some(setting) = powerchute::find_usage_by_name(setting_name) else {
            continue;
        };
        if let Ok(value) = read_powerchute_setting(driver, setting) {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

#[cfg(not(target_os = "linux"))]
fn read_powerchute_setting(
    _driver: &PowerChuteDriver,
    _setting: &powerchute::PowerChuteUsage,
) -> AppResult<i32> {
    Err(app_error(
        "PowerChute HID settings are currently implemented for Linux only",
    ))
}

#[cfg(not(target_os = "linux"))]
fn setting_range(
    _driver: &PowerChuteDriver,
    _setting: &powerchute::PowerChuteUsage,
) -> AppResult<Option<SettingValueRange>> {
    Ok(None)
}

#[cfg(target_os = "linux")]
fn write_powerchute_setting(
    driver: &PowerChuteDriver,
    setting: &powerchute::PowerChuteUsage,
    value: i32,
) -> AppResult<()> {
    driver.write_hid_path(setting.path.collection, setting.path.usage_code, value)
}

#[cfg(not(target_os = "linux"))]
fn write_powerchute_setting(
    _driver: &PowerChuteDriver,
    _setting: &powerchute::PowerChuteUsage,
    _value: i32,
) -> AppResult<()> {
    Err(app_error(
        "PowerChute HID settings are currently implemented for Linux only",
    ))
}

fn load_api_token(config: &AgentConfig) -> AppResult<String> {
    let path = std::env::var_os("OPENAPC_API_TOKEN_FILE")
        .map(PathBuf::from)
        .or_else(|| config.web_token_file.clone())
        .ok_or_else(|| app_error("web API is enabled but no bearer token file is configured"))?;
    let token = fs::read_to_string(&path)?;
    let token = token.trim().to_string();
    if token.is_empty() {
        Err(app_error(format!(
            "web API bearer token file {} is empty",
            path.display()
        )))
    } else {
        Ok(token)
    }
}

fn require_api_writes(config: &AgentConfig) -> Result<(), ApiError> {
    if config.web_allow_writes {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "API writes are disabled; set web.allow_writes = true to enable this endpoint",
        ))
    }
}

fn require_api_power_off(config: &AgentConfig) -> Result<(), ApiError> {
    if config.web_allow_power_off {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "UPS output shutdown is disabled for the API; set web.allow_power_off = true to enable this endpoint",
        ))
    }
}

fn require_general_powerchute_write(setting: &powerchute::PowerChuteUsage) -> Result<(), ApiError> {
    if is_general_powerchute_write(setting) {
        return Ok(());
    }

    let coverage = powerchute::usage_coverage(setting);
    Err(ApiError::new(
        StatusCode::FORBIDDEN,
        format!(
            "{} cannot be changed through general settings (risk={}); use a dedicated endpoint or TOML config",
            setting.name, coverage.risk
        ),
    ))
}

fn is_general_powerchute_write(setting: &powerchute::PowerChuteUsage) -> bool {
    powerchute::is_named_write_supported(setting)
        && powerchute::usage_coverage(setting).risk == "config"
}

#[derive(Debug, Clone, Copy)]
struct GeneralConfigSetting {
    name: &'static str,
    section: &'static str,
    key: &'static str,
    label: &'static str,
    description: &'static str,
    value_kind: &'static str,
    unit: Option<&'static str>,
    minimum: Option<u64>,
    maximum: Option<u64>,
    step: Option<u64>,
}

#[derive(Debug, Clone)]
struct ParsedGeneralConfigValue {
    value: String,
    decoded: String,
}

const GENERAL_CONFIG_SETTINGS: &[GeneralConfigSetting] = &[
    GeneralConfigSetting {
        name: "agent.poll_interval_secs",
        section: "agent",
        key: "poll_interval_secs",
        label: "Poll interval",
        description: "How often OpenAPC samples UPS telemetry.",
        value_kind: "integer",
        unit: Some("s"),
        minimum: Some(1),
        maximum: None,
        step: Some(1),
    },
    GeneralConfigSetting {
        name: "history.retention_hours",
        section: "history",
        key: "retention_hours",
        label: "Telemetry retention",
        description: "How long OpenAPC keeps dashboard telemetry history in memory and on disk.",
        value_kind: "integer",
        unit: Some("h"),
        minimum: Some(1),
        maximum: None,
        step: Some(1),
    },
    GeneralConfigSetting {
        name: "ups.low_runtime_secs",
        section: "ups",
        key: "low_runtime_secs",
        label: "Low runtime threshold",
        description: "Remaining runtime threshold that can schedule host shutdown.",
        value_kind: "integer",
        unit: Some("s"),
        minimum: Some(0),
        maximum: None,
        step: Some(1),
    },
    GeneralConfigSetting {
        name: "ups.low_battery_percent",
        section: "ups",
        key: "low_battery_percent",
        label: "Low battery threshold",
        description: "Battery capacity threshold that can schedule host shutdown.",
        value_kind: "integer",
        unit: Some("%"),
        minimum: Some(0),
        maximum: Some(100),
        step: Some(1),
    },
    GeneralConfigSetting {
        name: "ups.output_load_threshold_percent",
        section: "ups",
        key: "output_load_threshold_percent",
        label: "Output load event threshold",
        description:
            "Current UPS output load percentage that causes OpenAPC to record an output-load event.",
        value_kind: "integer",
        unit: Some("%"),
        minimum: Some(20),
        maximum: Some(100),
        step: Some(5),
    },
    GeneralConfigSetting {
        name: "shutdown.delay_secs",
        section: "shutdown",
        key: "delay_secs",
        label: "Shutdown delay",
        description:
            "Delay before OpenAPC starts the host shutdown sequence after thresholds are crossed.",
        value_kind: "integer",
        unit: Some("s"),
        minimum: Some(0),
        maximum: None,
        step: Some(1),
    },
    GeneralConfigSetting {
        name: "shutdown.grace_secs",
        section: "shutdown",
        key: "grace_secs",
        label: "Shutdown grace",
        description:
            "Additional host shutdown grace interval used before immediate shutdown execution.",
        value_kind: "integer",
        unit: Some("s"),
        minimum: Some(0),
        maximum: None,
        step: Some(1),
    },
    GeneralConfigSetting {
        name: "notify.all",
        section: "notify",
        key: "all",
        label: "Notify all users",
        description: "Send wall notifications to all logged-in users when power events occur.",
        value_kind: "boolean",
        unit: None,
        minimum: None,
        maximum: None,
        step: None,
    },
];

fn find_general_config_setting(name: &str) -> Option<&'static GeneralConfigSetting> {
    let normalized = normalize_general_config_name(name);
    GENERAL_CONFIG_SETTINGS
        .iter()
        .find(|setting| setting.name == normalized)
}

fn general_config_setting_response(
    setting: &'static GeneralConfigSetting,
    config: &AgentConfig,
) -> GeneralConfigSettingResponse {
    let value = general_config_value(setting, config);
    GeneralConfigSettingResponse {
        name: setting.name.to_string(),
        section: setting.section.to_string(),
        key: setting.key.to_string(),
        label: setting.label.to_string(),
        description: setting.description.to_string(),
        value_kind: setting.value_kind.to_string(),
        unit: setting.unit.map(str::to_string),
        minimum: setting.minimum,
        maximum: setting.maximum,
        step: setting.step,
        value: value.value,
        decoded: value.decoded,
        writable: true,
    }
}

fn general_config_value(
    setting: &'static GeneralConfigSetting,
    config: &AgentConfig,
) -> ParsedGeneralConfigValue {
    let value = match setting.name {
        "agent.poll_interval_secs" => config.poll_interval_secs.to_string(),
        "history.retention_hours" => config.history_retention_hours.to_string(),
        "ups.low_runtime_secs" => config.low_runtime_secs.to_string(),
        "ups.low_battery_percent" => config.low_battery_percent.to_string(),
        "ups.output_load_threshold_percent" => config.output_load_threshold_percent.to_string(),
        "shutdown.delay_secs" => config.shutdown_delay_secs.to_string(),
        "shutdown.grace_secs" => config.shutdown_grace_secs.to_string(),
        "notify.all" => config.notify_all.to_string(),
        _ => String::new(),
    };
    let decoded = decode_general_config_value(setting, &value);
    ParsedGeneralConfigValue { value, decoded }
}

fn apply_general_config_value(
    setting: &'static GeneralConfigSetting,
    config: &mut AgentConfig,
    input: &str,
) -> Result<ParsedGeneralConfigValue, String> {
    let value = input.trim();
    if value.is_empty() {
        return Err(format!("{} requires a value", setting.name));
    }

    match setting.name {
        "agent.poll_interval_secs" => {
            let parsed = parse_general_u64(setting, value)?;
            if parsed == 0 {
                return Err("agent.poll_interval_secs must be greater than zero".to_string());
            }
            config.poll_interval_secs = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        "ups.low_runtime_secs" => {
            let parsed = parse_general_u64(setting, value)?;
            config.low_runtime_secs = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        "history.retention_hours" => {
            let parsed = parse_general_u64(setting, value)?;
            if parsed == 0 {
                return Err("history.retention_hours must be greater than zero".to_string());
            }
            config.history_retention_hours = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        "ups.low_battery_percent" => {
            let parsed = parse_general_u8(setting, value)?;
            if parsed > 100 {
                return Err("ups.low_battery_percent must be between 0 and 100".to_string());
            }
            config.low_battery_percent = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        "ups.output_load_threshold_percent" => {
            let parsed = parse_general_u8(setting, value)?;
            if !(20..=100).contains(&parsed) {
                return Err(
                    "ups.output_load_threshold_percent must be between 20 and 100".to_string(),
                );
            }
            config.output_load_threshold_percent = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        "shutdown.delay_secs" => {
            let parsed = parse_general_u64(setting, value)?;
            config.shutdown_delay_secs = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        "shutdown.grace_secs" => {
            let parsed = parse_general_u64(setting, value)?;
            config.shutdown_grace_secs = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        "notify.all" => {
            let parsed = parse_general_bool(setting, value)?;
            config.notify_all = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        _ => Err(format!("{} is not a general setting", setting.name)),
    }
}

fn parsed_general_value(
    setting: &'static GeneralConfigSetting,
    value: String,
) -> ParsedGeneralConfigValue {
    ParsedGeneralConfigValue {
        decoded: decode_general_config_value(setting, &value),
        value,
    }
}

fn decode_general_config_value(setting: &'static GeneralConfigSetting, value: &str) -> String {
    match setting.unit {
        Some(unit) => format!("{value}{unit}"),
        None => value.to_string(),
    }
}

fn parse_general_u64(setting: &'static GeneralConfigSetting, value: &str) -> Result<u64, String> {
    value
        .trim()
        .parse::<u64>()
        .map_err(|_| format!("{} must be a non-negative integer", setting.name))
}

fn parse_general_u8(setting: &'static GeneralConfigSetting, value: &str) -> Result<u8, String> {
    value
        .trim()
        .parse::<u8>()
        .map_err(|_| format!("{} must be an integer between 0 and 255", setting.name))
}

fn parse_general_bool(setting: &'static GeneralConfigSetting, value: &str) -> Result<bool, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => Err(format!("{} must be true or false", setting.name)),
    }
}

fn write_general_config_value(
    path: &FsPath,
    setting: &'static GeneralConfigSetting,
    value: &ParsedGeneralConfigValue,
) -> AppResult<()> {
    let contents = fs::read_to_string(path)?;
    let next = if path.extension().and_then(|value| value.to_str()) == Some("toml") {
        rewrite_toml_setting(&contents, setting, &value.value)
    } else {
        rewrite_ini_setting(&contents, setting, &value.value)
    };
    validate_config_contents(path, &next)?;

    let permissions = fs::metadata(path)?.permissions();
    let backup_path = config_backup_path(path);
    crate::persistence::atomic_write(&backup_path, contents.as_bytes(), Some(permissions.clone()))?;
    crate::persistence::atomic_write(path, next.as_bytes(), Some(permissions))?;
    Ok(())
}

fn validate_config_contents(path: &FsPath, contents: &str) -> AppResult<()> {
    if path.extension().and_then(|value| value.to_str()) == Some("toml") {
        AgentConfig::from_toml_str(contents)?;
    } else {
        AgentConfig::from_ini_str(contents)?;
    }
    Ok(())
}

fn config_backup_path(path: &FsPath) -> PathBuf {
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("openapc.conf");
    path.with_file_name(format!("{file_name}.bak"))
}

fn rewrite_toml_setting(
    contents: &str,
    setting: &'static GeneralConfigSetting,
    value: &str,
) -> String {
    rewrite_section_setting(contents, setting.section, setting.key, value)
}

fn rewrite_ini_setting(
    contents: &str,
    setting: &'static GeneralConfigSetting,
    value: &str,
) -> String {
    rewrite_section_setting(contents, setting.section, setting.key, value)
}

fn rewrite_section_setting(contents: &str, section: &str, key: &str, value: &str) -> String {
    let had_trailing_newline = contents.ends_with('\n');
    let mut lines = contents.lines().map(str::to_string).collect::<Vec<_>>();
    let mut current_section = String::new();
    let mut section_start = None;
    let mut section_end = lines.len();

    for index in 0..lines.len() {
        let trimmed = lines[index].trim().to_string();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if section_start.is_some() {
                section_end = index;
                break;
            }
            current_section = trimmed[1..trimmed.len() - 1].trim().to_ascii_lowercase();
            if current_section == section {
                section_start = Some(index);
            }
            continue;
        }

        if section_start.is_some()
            && current_section == section
            && setting_line_key(&trimmed).as_deref() == Some(key)
        {
            lines[index] = format!("{key} = {value}");
            return join_config_lines(lines, had_trailing_newline);
        }
    }

    if section_start.is_some() {
        lines.insert(section_end, format!("{key} = {value}"));
        return join_config_lines(lines, had_trailing_newline);
    }

    if !lines.is_empty() && !lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.push(String::new());
    }
    lines.push(format!("[{section}]"));
    lines.push(format!("{key} = {value}"));
    join_config_lines(lines, true)
}

fn setting_line_key(trimmed: &str) -> Option<String> {
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
        return None;
    }
    trimmed
        .split_once('=')
        .map(|(key, _)| key.trim().to_ascii_lowercase().replace('-', "_"))
}

fn join_config_lines(lines: Vec<String>, trailing_newline: bool) -> String {
    let mut contents = lines.join("\n");
    if trailing_newline && !contents.ends_with('\n') {
        contents.push('\n');
    }
    contents
}

fn normalize_general_config_name(name: &str) -> String {
    name.trim().to_ascii_lowercase().replace('-', "_")
}

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn from_app_error(err: Box<dyn std::error::Error + Send + Sync>) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, err.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorResponse {
                error: self.message,
            }),
        )
            .into_response()
    }
}

#[derive(Debug, Serialize)]
struct ErrorResponse {
    error: String,
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    service: String,
    version: String,
    api_version: String,
    status: String,
    driver: Option<String>,
    line_state: Option<String>,
    latest_snapshot_timestamp_secs: Option<u64>,
    last_successful_snapshot_timestamp_secs: Option<u64>,
    snapshot_age_secs: Option<u64>,
    stale_after_secs: u64,
}

#[derive(Debug, Serialize)]
struct SnapshotResponse {
    driver: String,
    timestamp_secs: u64,
    snapshot: crate::ups::UpsSnapshot,
    shutdown_status: ShutdownStatusResponse,
    runtime_calibration_status: RuntimeCalibrationStatusResponse,
}

#[derive(Debug, Deserialize)]
struct EventsQuery {
    limit: Option<usize>,
    since_secs: Option<u64>,
    until_secs: Option<u64>,
    kind: Option<String>,
    severity: Option<String>,
}

#[derive(Debug, Serialize)]
struct EventsResponse {
    events: Vec<EventResponse>,
}

#[derive(Debug, Serialize)]
struct EventResponse {
    id: String,
    read: bool,
    timestamp_secs: u64,
    kind: String,
    severity: String,
    message: String,
}

#[derive(Debug, Deserialize)]
struct EventReadRequest {
    read: bool,
}

#[derive(Debug, Serialize)]
struct EventActionResponse {
    id: Option<String>,
    read: Option<bool>,
    deleted: Option<bool>,
    count: Option<usize>,
}

#[derive(Debug, Serialize)]
struct HistoryResponse {
    points: Vec<HistoryPoint>,
}

#[derive(Debug, Serialize)]
struct HistoryPoint {
    timestamp_secs: u64,
    battery_capacity_percent: Option<u8>,
    runtime_remaining_secs: Option<u64>,
    load_percent: Option<u8>,
    line_state: crate::ups::LineState,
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
struct EnergyResetResponse {
    energy_kwh: f64,
}

#[derive(Debug, Serialize)]
struct GeneralConfigSettingsResponse {
    settings: Vec<GeneralConfigSettingResponse>,
}

#[derive(Debug, Serialize)]
struct GeneralConfigSettingResponse {
    name: String,
    section: String,
    key: String,
    label: String,
    description: String,
    value_kind: String,
    unit: Option<String>,
    minimum: Option<u64>,
    maximum: Option<u64>,
    step: Option<u64>,
    value: String,
    decoded: String,
    writable: bool,
}

#[derive(Debug, Serialize)]
struct GeneralConfigWriteResponse {
    name: String,
    input: String,
    value: String,
    decoded: String,
    persisted: bool,
}

#[derive(Debug, Serialize)]
struct SettingsListResponse {
    settings: Vec<SettingResponse>,
}

#[derive(Debug, Serialize)]
struct SettingResponse {
    name: String,
    target: String,
    domain: String,
    access: String,
    risk: String,
    openapc: String,
    value_kind: String,
    unit: Option<String>,
    allowed_values: Option<String>,
    minimum: Option<i32>,
    maximum: Option<i32>,
    step: Option<i32>,
    general_write: bool,
    available: bool,
    value: Option<i32>,
    decoded: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WriteSettingRequest {
    #[serde(deserialize_with = "deserialize_setting_value")]
    value: String,
}

fn deserialize_setting_value<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    match value {
        serde_json::Value::String(value) => Ok(value),
        serde_json::Value::Number(value) => Ok(value.to_string()),
        serde_json::Value::Bool(value) => Ok(value.to_string()),
        serde_json::Value::Null => Ok(String::new()),
        other => Err(serde::de::Error::custom(format!(
            "setting value must be a string, number, or boolean, got {other}"
        ))),
    }
}

#[derive(Debug, Serialize)]
struct SettingWriteResponse {
    name: String,
    target: String,
    input: String,
    written: i32,
    current: i32,
    decoded: String,
}

#[derive(Debug, Serialize)]
struct ShutdownTargetResponse {
    target: String,
    current: Option<i32>,
}

#[derive(Debug, Deserialize)]
struct OutputShutdownRequest {
    seconds: i32,
}

#[derive(Debug, Serialize)]
struct OutputShutdownResponse {
    target: String,
    delay_secs: i32,
    written: i32,
    current: Option<i32>,
}

#[derive(Debug, Serialize)]
struct TestCommandResponse {
    command: String,
    target: String,
    written: i32,
    current: Option<i32>,
    status: String,
}

#[derive(Debug, Serialize)]
struct ConfigResponse {
    agent: AgentConfigResponse,
    history: HistoryConfigResponse,
    ups: UpsConfigResponse,
    shutdown: ShutdownConfigResponse,
    notify: NotifyConfigResponse,
    web: WebConfigResponse,
}

impl ConfigResponse {
    fn from_config(config: &AgentConfig) -> Self {
        Self {
            agent: AgentConfigResponse {
                poll_interval_secs: config.poll_interval_secs,
            },
            history: HistoryConfigResponse {
                retention_hours: config.history_retention_hours,
                log_file: display_path(config.telemetry_history_log().as_ref()),
            },
            ups: UpsConfigResponse {
                driver: config.ups_driver.as_str().to_string(),
                low_runtime_secs: config.low_runtime_secs,
                low_battery_percent: config.low_battery_percent,
                output_load_threshold_percent: config.output_load_threshold_percent,
                turn_off_on_shutdown: config.ups_turn_off_on_shutdown,
                turn_off_delay_secs: config.ups_turn_off_delay_secs,
                mock_state_file: display_path(config.mock_state_file.as_ref()),
                serial_port: display_path(config.serial_port.as_ref()),
                serial_baud_rate: config.serial_baud_rate,
                usb_device: display_path(config.usb_hidraw_path.as_ref()),
                usb_report_id: config.usb_report_id,
                usb_report_size: config.usb_report_size,
            },
            shutdown: ShutdownConfigResponse {
                execute: config.execute_shutdown,
                delay_secs: config.shutdown_delay_secs,
                grace_secs: config.shutdown_grace_secs,
            },
            notify: NotifyConfigResponse {
                all: config.notify_all,
            },
            web: WebConfigResponse {
                enabled: config.web_enabled,
                bind: config.web_bind.clone(),
                token_configured: std::env::var_os("OPENAPC_API_TOKEN_FILE").is_some()
                    || config.web_token_file.is_some(),
                allow_writes: config.web_allow_writes,
                allow_power_off: config.web_allow_power_off,
            },
        }
    }
}

#[derive(Debug, Serialize)]
struct AgentConfigResponse {
    poll_interval_secs: u64,
}

#[derive(Debug, Serialize)]
struct HistoryConfigResponse {
    retention_hours: u64,
    log_file: Option<String>,
}

#[derive(Debug, Serialize)]
struct UpsConfigResponse {
    driver: String,
    low_runtime_secs: u64,
    low_battery_percent: u8,
    output_load_threshold_percent: u8,
    turn_off_on_shutdown: bool,
    turn_off_delay_secs: u64,
    mock_state_file: Option<String>,
    serial_port: Option<String>,
    serial_baud_rate: Option<u32>,
    usb_device: Option<String>,
    usb_report_id: u8,
    usb_report_size: usize,
}

#[derive(Debug, Serialize)]
struct ShutdownConfigResponse {
    execute: bool,
    delay_secs: u64,
    grace_secs: u64,
}

#[derive(Debug, Serialize)]
struct NotifyConfigResponse {
    all: bool,
}

#[derive(Debug, Serialize)]
struct WebConfigResponse {
    enabled: bool,
    bind: String,
    token_configured: bool,
    allow_writes: bool,
    allow_power_off: bool,
}

fn display_path(path: Option<&PathBuf>) -> Option<String> {
    path.map(|path| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{Event, EventKind};
    use crate::ups::{LineState, UpsSnapshot};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[tokio::test]
    async fn event_handlers_update_read_state_and_delete_persisted_events() {
        let log_path = temp_event_log_path("event-handlers");
        let _ = std::fs::remove_file(&log_path);

        let config = AgentConfig {
            event_log: Some(log_path.clone()),
            web_allow_writes: true,
            ..AgentConfig::default()
        };
        let shared_state = SharedAgentState::new(config);
        let history = shared_state.event_history();
        let first = test_event(1, EventKind::Info, "first");
        let second = test_event(2, EventKind::OnBattery, "second");
        let first_id = first.id();
        let second_id = second.id();
        history.push(first);
        history.push(second);

        let state = Arc::new(ApiState {
            config_path: None,
            shared_state,
            token: Arc::from("test"),
        });

        let _ = update_event_read(
            State(state.clone()),
            Path(first_id.clone()),
            Json(EventReadRequest { read: true }),
        )
        .await
        .expect("mark event read");

        let Json(events) = list_events(
            State(state.clone()),
            Query(EventsQuery {
                limit: Some(500),
                since_secs: None,
                until_secs: None,
                kind: None,
                severity: None,
            }),
        )
        .await;
        let first_response = events
            .events
            .iter()
            .find(|event| event.id == first_id)
            .expect("first event");
        assert!(first_response.read);

        let _ = delete_event(State(state.clone()), Path(second_id.clone()))
            .await
            .expect("delete event");
        assert!(!history
            .recent(500)
            .iter()
            .any(|event| event.id() == second_id));

        let contents = std::fs::read_to_string(&log_path).expect("rewritten event log");
        assert!(contents.contains("[info] first"));
        assert!(!contents.contains("[on_battery] second"));

        let _ = delete_all_events(State(state))
            .await
            .expect("delete all events");
        assert!(history.recent(500).is_empty());

        let contents = std::fs::read_to_string(&log_path).expect("cleared event log");
        assert!(contents.is_empty());
        let _ = std::fs::remove_file(&log_path);
        let _ = std::fs::remove_file(crate::events::event_read_state_path(&log_path));
    }

    #[tokio::test]
    async fn event_mutations_require_write_permission() {
        let shared_state = SharedAgentState::new(AgentConfig::default());
        let event = test_event(1, EventKind::Info, "first");
        let event_id = event.id();
        shared_state.event_history().push(event);
        let state = Arc::new(ApiState {
            config_path: None,
            shared_state,
            token: Arc::from("test"),
        });

        let read_error = update_event_read(
            State(state.clone()),
            Path(event_id.clone()),
            Json(EventReadRequest { read: true }),
        )
        .await
        .expect_err("read state mutation should be forbidden");
        assert_eq!(read_error.status, StatusCode::FORBIDDEN);

        let delete_error = delete_event(State(state), Path(event_id))
            .await
            .expect_err("event deletion should be forbidden");
        assert_eq!(delete_error.status, StatusCode::FORBIDDEN);
    }

    #[test]
    fn health_status_distinguishes_starting_degraded_and_stale() {
        assert_eq!(classify_health(None, 100, 15), "starting");
        let mut snapshot = UpsSnapshot {
            line_state: LineState::Unknown,
            ..UpsSnapshot::default()
        };
        let latest = crate::agent::LatestSnapshot {
            driver_name: "mock".to_string(),
            timestamp_secs: 90,
            snapshot: snapshot.clone(),
        };
        assert_eq!(classify_health(Some(&latest), 100, 15), "degraded");

        snapshot.line_state = LineState::Online;
        let healthy = crate::agent::LatestSnapshot { snapshot, ..latest };
        assert_eq!(classify_health(Some(&healthy), 100, 15), "healthy");
        assert_eq!(classify_health(Some(&healthy), 106, 15), "stale");
    }

    #[tokio::test]
    async fn health_retains_last_successful_sample_after_communication_loss() {
        let shared_state = SharedAgentState::new(AgentConfig::default());
        shared_state.set_snapshot(
            "mock",
            &UpsSnapshot {
                line_state: LineState::Online,
                ..UpsSnapshot::default()
            },
        );
        let successful_at = shared_state
            .last_successful_snapshot_timestamp_secs()
            .expect("successful sample timestamp");
        shared_state.set_communication_lost("mock", "test communication loss");
        let state = Arc::new(ApiState {
            config_path: None,
            shared_state,
            token: Arc::from("test"),
        });

        let Json(response) = health(State(state.clone())).await;
        assert_eq!(response.status, "degraded");
        assert_eq!(response.line_state.as_deref(), Some("unknown"));
        assert_eq!(
            response.last_successful_snapshot_timestamp_secs,
            Some(successful_at)
        );

        let shared_state = state.shared_state.clone();
        shared_state.set_snapshot(
            "mock",
            &UpsSnapshot {
                line_state: LineState::Online,
                ..UpsSnapshot::default()
            },
        );
        let Json(recovered) = health(State(state)).await;
        assert_eq!(recovered.status, "healthy");
        assert_eq!(recovered.line_state.as_deref(), Some("online"));
    }

    #[test]
    fn output_shutdown_requires_separate_power_off_permission() {
        let denied = require_api_power_off(&AgentConfig::default())
            .expect_err("power off should be disabled by default");
        assert_eq!(denied.status, StatusCode::FORBIDDEN);
        assert!(require_api_power_off(&AgentConfig {
            web_allow_power_off: true,
            ..AgentConfig::default()
        })
        .is_ok());
    }

    #[test]
    fn generic_powerchute_writes_only_allow_general_settings_subset() {
        let power_setting =
            powerchute::find_usage_by_name("APC_SHUTDOWN_DELAY").expect("power-control setting");
        let config_setting =
            powerchute::find_usage_by_name("INPUT_HI_VOLTAGE_XFER").expect("config setting");
        let test_setting = powerchute::find_usage_by_name("TEST").expect("test command setting");
        let schedule_setting =
            powerchute::find_usage_by_name("APC_TEST_SCHEDULE").expect("diagnostic schedule");

        assert!(require_general_powerchute_write(config_setting).is_ok());
        assert!(require_general_powerchute_write(power_setting).is_err());
        assert!(require_general_powerchute_write(test_setting).is_err());
        assert!(require_general_powerchute_write(schedule_setting).is_err());
    }

    #[tokio::test]
    async fn general_config_write_updates_runtime_config() {
        let config = AgentConfig {
            web_allow_writes: true,
            low_battery_percent: 15,
            output_load_threshold_percent: 100,
            ..AgentConfig::default()
        };
        let shared_state = SharedAgentState::new(config);
        let state = Arc::new(ApiState {
            config_path: None,
            shared_state: shared_state.clone(),
            token: Arc::from("test"),
        });

        let Json(response) = write_general_config_setting(
            State(state),
            Path("ups.low_battery_percent".to_string()),
            Json(WriteSettingRequest {
                value: "25".to_string(),
            }),
        )
        .await
        .expect("write general config");

        assert_eq!(response.name, "ups.low_battery_percent");
        assert_eq!(response.value, "25");
        assert_eq!(shared_state.config().low_battery_percent, 25);

        let Json(response) = write_general_config_setting(
            State(Arc::new(ApiState {
                config_path: None,
                shared_state: shared_state.clone(),
                token: Arc::from("test"),
            })),
            Path("ups.output_load_threshold_percent".to_string()),
            Json(WriteSettingRequest {
                value: "95".to_string(),
            }),
        )
        .await
        .expect("write output load threshold");

        assert_eq!(response.name, "ups.output_load_threshold_percent");
        assert_eq!(response.value, "95");
        assert_eq!(shared_state.config().output_load_threshold_percent, 95);

        let Json(response) = write_general_config_setting(
            State(Arc::new(ApiState {
                config_path: None,
                shared_state: shared_state.clone(),
                token: Arc::from("test"),
            })),
            Path("history.retention_hours".to_string()),
            Json(WriteSettingRequest {
                value: "168".to_string(),
            }),
        )
        .await
        .expect("write history retention");

        assert_eq!(response.name, "history.retention_hours");
        assert_eq!(response.value, "168");
        assert_eq!(shared_state.config().history_retention_hours, 168);

        let Json(response) = write_general_config_setting(
            State(Arc::new(ApiState {
                config_path: None,
                shared_state: shared_state.clone(),
                token: Arc::from("test"),
            })),
            Path("shutdown.delay_secs".to_string()),
            Json(WriteSettingRequest {
                value: "1000".to_string(),
            }),
        )
        .await
        .expect("write shutdown delay");

        assert_eq!(response.name, "shutdown.delay_secs");
        assert_eq!(response.value, "1000");
        assert_eq!(shared_state.config().shutdown_delay_secs, 1000);
    }

    #[test]
    fn write_setting_request_accepts_numeric_json_values() {
        let request: WriteSettingRequest =
            serde_json::from_str(r#"{"value":600}"#).expect("numeric value request");

        assert_eq!(request.value, "600");
    }

    #[tokio::test]
    async fn energy_reset_requires_write_permission() {
        let shared_state = SharedAgentState::new(AgentConfig::default());
        let state = Arc::new(ApiState {
            config_path: None,
            shared_state: shared_state.clone(),
            token: Arc::from("test"),
        });

        let denied = create_energy_reset(State(state))
            .await
            .expect_err("writes disabled");
        assert_eq!(denied.status, StatusCode::FORBIDDEN);

        shared_state
            .replace_config(AgentConfig {
                web_allow_writes: true,
                ..AgentConfig::default()
            })
            .expect("replace config");
        let state = Arc::new(ApiState {
            config_path: None,
            shared_state,
            token: Arc::from("test"),
        });

        let Json(response) = create_energy_reset(State(state))
            .await
            .expect("reset energy");
        assert_eq!(response.energy_kwh, 0.0);
    }

    #[test]
    fn general_config_settings_do_not_expose_dangerous_switches() {
        assert!(find_general_config_setting("shutdown.execute").is_none());
        assert!(find_general_config_setting("web.allow_writes").is_none());
        assert!(find_general_config_setting("web.allow_power_off").is_none());
        assert!(find_general_config_setting("ups.turn_off_on_shutdown").is_none());
    }

    #[test]
    fn general_config_rewrite_preserves_existing_file_shape() {
        let setting = find_general_config_setting("ups.low_battery_percent").unwrap();
        let next = rewrite_toml_setting(
            "[ups]\nlow_battery_percent = 15\n\n[web]\nallow_writes = true\n",
            setting,
            "30",
        );

        assert!(next.contains("[ups]\nlow_battery_percent = 30"));
        assert!(next.contains("[web]\nallow_writes = true"));
    }

    #[test]
    fn general_config_write_is_atomic_and_keeps_previous_backup() {
        let path = temp_path("atomic-config", "toml");
        let backup_path = config_backup_path(&path);
        let original = "[ups]\nlow_battery_percent = 15\n";
        std::fs::write(&path, original).expect("write original config");
        let setting = find_general_config_setting("ups.low_battery_percent").unwrap();
        let value = ParsedGeneralConfigValue {
            value: "30".to_string(),
            decoded: "30%".to_string(),
        };

        write_general_config_value(&path, setting, &value).expect("replace config");

        let next = std::fs::read_to_string(&path).expect("read replaced config");
        assert!(next.contains("low_battery_percent = 30"));
        assert_eq!(
            std::fs::read_to_string(&backup_path).expect("read config backup"),
            original
        );
        AgentConfig::from_file(&path).expect("parse replaced config");
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(backup_path);
    }

    #[test]
    fn invalid_config_is_not_replaced_or_backed_up() {
        let path = temp_path("invalid-config", "toml");
        let backup_path = config_backup_path(&path);
        let original = "[unknown]\nvalue = 1\n";
        std::fs::write(&path, original).expect("write invalid original config");
        let setting = find_general_config_setting("ups.low_battery_percent").unwrap();
        let value = ParsedGeneralConfigValue {
            value: "30".to_string(),
            decoded: "30%".to_string(),
        };

        assert!(write_general_config_value(&path, setting, &value).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).expect("read unchanged config"),
            original
        );
        assert!(!backup_path.exists());
        let _ = std::fs::remove_file(path);
    }

    fn test_event(timestamp_secs: u64, kind: EventKind, message: &str) -> Event {
        Event::with_timestamp(timestamp_secs, kind, message)
    }

    fn temp_event_log_path(name: &str) -> PathBuf {
        temp_path(name, "log")
    }

    fn temp_path(name: &str, extension: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "openapc-{name}-{}-{nanos}.{extension}",
            std::process::id()
        ))
    }
}
