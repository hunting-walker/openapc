use std::fs;
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use axum::extract::{Path, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::agent::SharedAgentState;
use crate::config::AgentConfig;
use crate::{app_error, powerchute, AppResult};

#[derive(Clone)]
struct ApiState {
    config: AgentConfig,
    shared_state: SharedAgentState,
    token: Arc<str>,
}

pub fn spawn_api_server(
    config: &AgentConfig,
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
        config: config.clone(),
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
        .route("/api/v1/events", get(list_events).delete(delete_all_events))
        .route("/api/v1/events/read", post(mark_all_events_read))
        .route(
            "/api/v1/events/{id}",
            delete(delete_event).put(update_event_read),
        )
        .route("/api/v1/ups/snapshot", get(snapshot))
        .route("/api/v1/ups/history", get(history))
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
    Json(HealthResponse {
        service: "openapc".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        api_version: "v1".to_string(),
        status: "ok".to_string(),
        driver: latest.as_ref().map(|snapshot| snapshot.driver_name.clone()),
        latest_snapshot_timestamp_secs: latest.map(|snapshot| snapshot.timestamp_secs),
    })
}

async fn config(State(state): State<Arc<ApiState>>) -> Json<ConfigResponse> {
    Json(ConfigResponse::from_config(&state.config))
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
    let history = state.shared_state.event_history();
    if !history.set_read(&id, body.read) {
        return Err(event_not_found(&id));
    }

    Ok(Json(EventActionResponse {
        id: Some(id),
        read: Some(body.read),
        deleted: None,
        count: None,
    }))
}

async fn mark_all_events_read(State(state): State<Arc<ApiState>>) -> Json<EventActionResponse> {
    let count = state.shared_state.event_history().mark_all_read();
    Json(EventActionResponse {
        id: None,
        read: Some(true),
        deleted: None,
        count: Some(count),
    })
}

async fn delete_event(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
) -> Result<Json<EventActionResponse>, ApiError> {
    let history = state.shared_state.event_history();
    if let Some(path) = &state.config.event_log {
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
    let history = state.shared_state.event_history();
    let count = if let Some(path) = &state.config.event_log {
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

    Ok(Json(SnapshotResponse {
        driver: latest.driver_name,
        timestamp_secs: latest.timestamp_secs,
        snapshot: latest.snapshot,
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

async fn list_settings(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<SettingsListResponse>, ApiError> {
    let driver = open_powerchute_driver(&state.config).map_err(ApiError::from_app_error)?;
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
    let driver = open_powerchute_driver(&state.config).map_err(ApiError::from_app_error)?;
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
    require_api_writes(&state.config)?;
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

    let parsed_value = powerchute::parse_value(setting, &body.value)
        .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, err))?;
    let driver = open_powerchute_driver(&state.config).map_err(ApiError::from_app_error)?;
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
    let driver = open_powerchute_driver(&state.config).map_err(ApiError::from_app_error)?;
    let (collection, usage_code) = driver
        .powerchute_shutdown_target()
        .map_err(ApiError::from_app_error)?;
    let target = powerchute::HidPath {
        collection,
        usage_code,
    };
    let current = driver
        .read_hid_path(collection, usage_code)
        .map_err(ApiError::from_app_error)?;

    Ok(Json(ShutdownTargetResponse {
        target: target.display(),
        current,
    }))
}

async fn create_output_shutdown(
    State(state): State<Arc<ApiState>>,
    Json(body): Json<OutputShutdownRequest>,
) -> Result<Json<OutputShutdownResponse>, ApiError> {
    require_api_power_off(&state.config)?;
    if body.seconds < 0 {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "seconds must be non-negative",
        ));
    }

    let driver = open_powerchute_driver(&state.config).map_err(ApiError::from_app_error)?;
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
        .map_err(ApiError::from_app_error)?;
    let current = driver
        .read_hid_path(collection, usage_code)
        .map_err(ApiError::from_app_error)?;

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
    run_test_command(&state.config, 1, "self-test").await
}

async fn create_runtime_calibration(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<TestCommandResponse>, ApiError> {
    run_test_command(&state.config, 2, "runtime-calibration").await
}

async fn abort_runtime_calibration(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<TestCommandResponse>, ApiError> {
    require_api_writes(&state.config)?;
    let driver = open_powerchute_driver(&state.config).map_err(ApiError::from_app_error)?;
    let target = powerchute::HID_PATH_TEST;
    driver
        .write_hid_path(target.collection, target.usage_code, 0)
        .map_err(ApiError::from_app_error)?;
    driver
        .write_hid_path(target.collection, target.usage_code, 3)
        .map_err(ApiError::from_app_error)?;
    let current = driver
        .read_hid_path(target.collection, target.usage_code)
        .map_err(ApiError::from_app_error)?;

    Ok(Json(TestCommandResponse {
        command: "abort-runtime-calibration".to_string(),
        target: target.display(),
        written: 3,
        current,
        status: powerchute::describe_test_status(current),
    }))
}

async fn run_test_command(
    config: &AgentConfig,
    command_value: i32,
    command: &str,
) -> Result<Json<TestCommandResponse>, ApiError> {
    require_api_writes(config)?;
    let driver = open_powerchute_driver(config).map_err(ApiError::from_app_error)?;
    let target = powerchute::HID_PATH_TEST;
    driver
        .write_hid_path(target.collection, target.usage_code, 0)
        .map_err(ApiError::from_app_error)?;
    tokio::time::sleep(Duration::from_secs(2)).await;
    driver
        .write_hid_path(target.collection, target.usage_code, command_value)
        .map_err(ApiError::from_app_error)?;
    let current = driver
        .read_hid_path(target.collection, target.usage_code)
        .map_err(ApiError::from_app_error)?;

    Ok(Json(TestCommandResponse {
        command: command.to_string(),
        target: target.display(),
        written: command_value,
        current,
        status: powerchute::describe_test_status(current),
    }))
}

fn setting_response(
    driver: &PowerChuteDriver,
    setting: &'static powerchute::PowerChuteUsage,
) -> SettingResponse {
    let coverage = powerchute::usage_coverage(setting);
    let value_info = powerchute::value_info(setting);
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
            allowed_values: powerchute::describe_allowed_values(setting),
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
            allowed_values: powerchute::describe_allowed_values(setting),
            available: false,
            value: None,
            decoded: None,
            error: Some(err.to_string()),
        },
    }
}

#[cfg(target_os = "linux")]
type PowerChuteDriver = crate::linux::HiddevStandardUpsDriver;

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

#[cfg(not(target_os = "linux"))]
fn read_powerchute_setting(
    _driver: &PowerChuteDriver,
    _setting: &powerchute::PowerChuteUsage,
) -> AppResult<i32> {
    Err(app_error(
        "PowerChute HID settings are currently implemented for Linux only",
    ))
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
    latest_snapshot_timestamp_secs: Option<u64>,
}

#[derive(Debug, Serialize)]
struct SnapshotResponse {
    driver: String,
    timestamp_secs: u64,
    snapshot: crate::ups::UpsSnapshot,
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
    available: bool,
    value: Option<i32>,
    decoded: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WriteSettingRequest {
    value: String,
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
    current: i32,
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
    current: i32,
}

#[derive(Debug, Serialize)]
struct TestCommandResponse {
    command: String,
    target: String,
    written: i32,
    current: i32,
    status: String,
}

#[derive(Debug, Serialize)]
struct ConfigResponse {
    agent: AgentConfigResponse,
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
            ups: UpsConfigResponse {
                driver: config.ups_driver.as_str().to_string(),
                low_runtime_secs: config.low_runtime_secs,
                low_battery_percent: config.low_battery_percent,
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
struct UpsConfigResponse {
    driver: String,
    low_runtime_secs: u64,
    low_battery_percent: u8,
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
    use std::time::{SystemTime, UNIX_EPOCH};

    #[tokio::test]
    async fn event_handlers_update_read_state_and_delete_persisted_events() {
        let log_path = temp_event_log_path("event-handlers");
        let _ = std::fs::remove_file(&log_path);

        let config = AgentConfig {
            event_log: Some(log_path.clone()),
            ..AgentConfig::default()
        };
        let shared_state = SharedAgentState::default();
        let history = shared_state.event_history();
        let first = test_event(1, EventKind::Info, "first");
        let second = test_event(2, EventKind::OnBattery, "second");
        let first_id = first.id();
        let second_id = second.id();
        history.push(first);
        history.push(second);

        let state = Arc::new(ApiState {
            config,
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
        let _ = std::fs::remove_file(log_path);
    }

    fn test_event(timestamp_secs: u64, kind: EventKind, message: &str) -> Event {
        Event::with_timestamp(timestamp_secs, kind, message)
    }

    fn temp_event_log_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("openapc-{name}-{}-{nanos}.log", std::process::id()))
    }
}
