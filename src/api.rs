#[cfg(test)]
use axum::extract::Query;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Deserializer, Serialize};
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use crate::agent::SharedAgentState;
#[cfg(test)]
use crate::config::WebKeyAccess;
use crate::config::{AgentConfig, UpsDriverKind};
use crate::{app_error, powerchute, AppResult};

mod auth;
mod config_routes;
mod event_routes;
mod health;
mod notify_routes;
mod stream_routes;
mod ui;
mod ups_routes;

use auth::{load_api_keys, require_bearer_token, session, ApiKey, AuthenticatedKey};
use config_routes::{
    config, list_general_config_settings, read_general_config_setting, write_general_config_setting,
};
#[cfg(test)]
use config_routes::{
    config_backup_path, find_general_config_setting, rewrite_toml_setting,
    write_general_config_value, ParsedGeneralConfigValue,
};
use event_routes::{
    delete_all_events, delete_event, list_events, mark_all_events_read, update_event_read,
};
#[cfg(test)]
use event_routes::{EventReadRequest, EventsQuery};
#[cfg(test)]
use health::classify_health;
use health::health;
use notify_routes::{
    create_notify_channel, delete_notify_channel, get_notify_config, send_test_notification,
    update_notify_channel, update_notify_settings,
};
use ui::FrontendAssets;
#[cfg(test)]
use ups_routes::require_api_power_off;
use ups_routes::{
    abort_runtime_calibration, create_energy_reset, create_output_shutdown,
    create_runtime_calibration, create_self_test, history, shutdown_target, snapshot,
};

#[derive(Clone)]
struct ApiState {
    config_path: Option<PathBuf>,
    shared_state: SharedAgentState,
    api_keys: Arc<[ApiKey]>,
    frontend: FrontendAssets,
}

impl ApiState {
    fn config(&self) -> AgentConfig {
        self.shared_state.config()
    }
}

pub fn describe_web_ui_mode(config: &AgentConfig) -> String {
    ui::describe_ui_mode(config)
}

pub fn spawn_api_server(
    config: &AgentConfig,
    config_path: Option<PathBuf>,
    shared_state: SharedAgentState,
) -> AppResult<Option<Vec<SocketAddr>>> {
    if !config.web_enabled {
        return Ok(None);
    }

    let api_keys = load_api_keys(config)?;
    let frontend = FrontendAssets::from_config(config)?;
    let bind_addrs = config.web_bind_addrs()?;
    let mut listeners = Vec::with_capacity(bind_addrs.len());
    let mut local_addrs = Vec::with_capacity(bind_addrs.len());
    for addr in bind_addrs {
        let listener = TcpListener::bind(addr)
            .map_err(|err| app_error(format!("failed to bind web.bind address {addr}: {err}")))?;
        listener.set_nonblocking(true)?;
        local_addrs.push(listener.local_addr()?);
        listeners.push(listener);
    }

    let state = Arc::new(ApiState {
        config_path,
        shared_state,
        api_keys: api_keys.into(),
        frontend,
    });

    let _handle = thread::Builder::new()
        .name("openapc-api".to_string())
        .spawn(move || run_api_thread(listeners, state))?;

    Ok(Some(local_addrs))
}

fn run_api_thread(listeners: Vec<TcpListener>, state: Arc<ApiState>) {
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
        let signal_state = state.clone();
        let watcher = tokio::spawn(async move {
            let mut stop_rx = signal_state.shared_state.subscribe_stop();
            loop {
                if crate::agent::is_process_stop_requested() {
                    signal_state.shared_state.request_stop();
                    break;
                }
                tokio::select! {
                    changed = stop_rx.changed() => {
                        if changed.is_err() || *stop_rx.borrow() {
                            break;
                        }
                    }
                    _ = tokio::time::sleep(std::time::Duration::from_millis(200)) => {}
                }
            }
        });

        let mut handles = Vec::with_capacity(listeners.len());
        for listener in listeners {
            let listener = match tokio::net::TcpListener::from_std(listener) {
                Ok(listener) => listener,
                Err(err) => {
                    eprintln!("openapc-api: failed to adopt TCP listener: {err}");
                    state.shared_state.request_stop();
                    return;
                }
            };
            let router = api_router(state.clone());
            let stop_rx = state.shared_state.subscribe_stop();
            handles.push(tokio::spawn(async move {
                if let Err(err) = axum::serve(listener, router)
                    .with_graceful_shutdown(wait_for_stop(stop_rx))
                    .await
                {
                    eprintln!("openapc-api: server stopped: {err}");
                }
            }));
        }

        for handle in handles {
            let _ = handle.await;
        }
        watcher.abort();
    });
}

async fn wait_for_stop(mut stop_rx: tokio::sync::watch::Receiver<bool>) {
    if *stop_rx.borrow() || crate::agent::is_process_stop_requested() {
        return;
    }
    while let Ok(()) = stop_rx.changed().await {
        if *stop_rx.borrow() {
            break;
        }
    }
}

fn api_router(state: Arc<ApiState>) -> Router {
    let api_v1 = Router::new()
        .route("/health", get(health))
        .route("/auth/session", get(session))
        .route("/config", get(config))
        .route(
            "/config/general-settings",
            get(list_general_config_settings),
        )
        .route(
            "/config/general-settings/{name}",
            get(read_general_config_setting).put(write_general_config_setting),
        )
        .route("/events", get(list_events).delete(delete_all_events))
        .route("/events/read", post(mark_all_events_read))
        .route("/events/{id}", delete(delete_event).put(update_event_read))
        .route("/notify/config", get(get_notify_config))
        .route("/notify/settings", put(update_notify_settings))
        .route("/notify/channels", post(create_notify_channel))
        .route(
            "/notify/channels/{name}",
            put(update_notify_channel).delete(delete_notify_channel),
        )
        .route("/notify/test", post(send_test_notification))
        .route("/ups/snapshot", get(snapshot))
        .route("/ups/history", get(history))
        .route("/ups/energy-resets", post(create_energy_reset))
        .route("/powerchute/settings", get(list_settings))
        .route(
            "/powerchute/settings/{name}",
            get(read_setting).put(write_setting),
        )
        .route("/ups/shutdown-target", get(shutdown_target))
        .route("/ups/output-shutdowns", post(create_output_shutdown))
        .route("/ups/self-tests", post(create_self_test))
        .route(
            "/ups/runtime-calibrations",
            post(create_runtime_calibration),
        )
        .route(
            "/ups/runtime-calibrations/current",
            delete(abort_runtime_calibration),
        )
        .route("/stream", get(stream_routes::stream_updates))
        .fallback(api_not_found)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            require_bearer_token,
        ));

    let api_scope = Router::new().nest("/v1", api_v1).fallback(api_not_found);
    let mut router = Router::new().nest("/api", api_scope);
    if state.frontend.is_enabled() {
        router = router.fallback(ui::serve_frontend);
    }
    router.with_state(state)
}

async fn api_not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "API endpoint not found")
}

async fn list_settings(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<SettingsListResponse>, ApiError> {
    let settings = run_powerchute_blocking(state, |_state, driver| {
        Ok(powerchute::POWERCHUTE_USB_USAGES
            .iter()
            .map(|setting| setting_response(driver, setting))
            .collect())
    })
    .await?;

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
    let response = run_powerchute_blocking(state, move |_state, driver| {
        let response = setting_response(driver, setting);
        if response.available {
            Ok(response)
        } else {
            Err(ApiError::new(
                StatusCode::NOT_FOUND,
                response
                    .error
                    .clone()
                    .unwrap_or_else(|| format!("{} is not available", setting.name)),
            ))
        }
    })
    .await?;
    Ok(Json(response))
}

async fn write_setting(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
    Path(name): Path<String>,
    Json(body): Json<WriteSettingRequest>,
) -> Result<Json<SettingWriteResponse>, ApiError> {
    require_api_writes(&state.config(), &key)?;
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
    let input_value = body.value;
    let current = run_powerchute_blocking(state.clone(), move |_state, driver| {
        if let Some(range) = setting_range(driver, setting).map_err(ApiError::from_app_error)? {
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
        write_powerchute_setting(driver, setting, parsed_value)
            .map_err(ApiError::from_app_error)?;
        read_powerchute_setting(driver, setting).map_err(ApiError::from_app_error)
    })
    .await?;

    record_audit_event(
        &state,
        &key,
        format!("updated PowerChute setting {}={current}", setting.name),
    );

    Ok(Json(SettingWriteResponse {
        name: setting.name.to_string(),
        target: setting.path.display(),
        input: input_value,
        written: parsed_value,
        current,
        decoded: powerchute::describe_value(setting, current),
    }))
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

    fn execute_powerchute_shutdown_after_delay(
        &self,
        _delay_secs: u64,
    ) -> AppResult<((u32, u32), i32)> {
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

fn require_api_writes(config: &AgentConfig, key: &AuthenticatedKey) -> Result<(), ApiError> {
    if !key.access.allows_writes() {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            format!("API key {} does not allow write operations", key.name),
        ));
    }
    if config.web_allow_writes {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "API writes are disabled; set web.allow_writes = true to enable this endpoint",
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

fn require_usb_powerchute_driver(config: &AgentConfig) -> Result<(), ApiError> {
    if config.ups_driver == UpsDriverKind::Usb {
        return Ok(());
    }
    Err(ApiError::new(
        StatusCode::NOT_FOUND,
        format!(
            "PowerChute USB HID features require ups_driver = \"usb\" (current driver: \"{}\")",
            config.ups_driver.as_str()
        ),
    ))
}

async fn run_powerchute_blocking<F, T>(state: Arc<ApiState>, task: F) -> Result<T, ApiError>
where
    F: FnOnce(&ApiState, &PowerChuteDriver) -> Result<T, ApiError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let config = state.config();
        require_usb_powerchute_driver(&config)?;
        let _hw_guard = state.shared_state.lock_hardware();
        let driver = open_powerchute_driver(&config).map_err(ApiError::from_app_error)?;
        task(&state, &driver)
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("hardware task failed: {err}"),
        )
    })?
}

fn is_general_powerchute_write(setting: &powerchute::PowerChuteUsage) -> bool {
    powerchute::is_named_write_supported(setting)
        && (powerchute::usage_coverage(setting).risk == "config"
            || setting.name == "APC_TEST_SCHEDULE")
}

fn log_api_event(state: &ApiState, event: crate::events::Event) {
    let history = state.shared_state.event_history();
    let config = state.config();
    let logger = crate::events::EventLogger::new(config.event_log).with_history(history);
    if let Err(err) = logger.log(&event) {
        eprintln!("openapc-api: failed to write event log: {err}");
    }
}

fn record_audit_event(state: &ApiState, key: &AuthenticatedKey, action: impl Into<String>) {
    log_api_event(
        state,
        crate::events::Event::new(
            crate::events::EventKind::Info,
            format!("audit(key={}): {}", key.name, action.into()),
        ),
    );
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
            api_keys: test_api_keys(),
            frontend: FrontendAssets::None,
        });

        let _ = update_event_read(
            State(state.clone()),
            test_key(WebKeyAccess::Write),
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

        let _ = delete_event(
            State(state.clone()),
            test_key(WebKeyAccess::Write),
            Path(second_id.clone()),
        )
        .await
        .expect("delete event");
        assert!(!history
            .recent(500)
            .iter()
            .any(|event| event.id() == second_id));

        let contents = std::fs::read_to_string(&log_path).expect("rewritten event log");
        assert!(contents.contains("[info] first"));
        assert!(!contents.contains("[on_battery] second"));

        let _ = delete_all_events(State(state), test_key(WebKeyAccess::Write))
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
            api_keys: test_api_keys(),
            frontend: FrontendAssets::None,
        });

        let read_error = update_event_read(
            State(state.clone()),
            test_key(WebKeyAccess::Write),
            Path(event_id.clone()),
            Json(EventReadRequest { read: true }),
        )
        .await
        .expect_err("read state mutation should be forbidden");
        assert_eq!(read_error.status, StatusCode::FORBIDDEN);

        let delete_error =
            delete_event(State(state), test_key(WebKeyAccess::Write), Path(event_id))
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
            api_keys: test_api_keys(),
            frontend: FrontendAssets::None,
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

    #[tokio::test]
    async fn health_exposes_device_conflicts_while_preserving_healthy_status() {
        let shared_state = SharedAgentState::new(AgentConfig::default());
        shared_state.set_snapshot(
            "hiddev-usb",
            &UpsSnapshot {
                line_state: LineState::Online,
                ..UpsSnapshot::default()
            },
        );
        let state = Arc::new(ApiState {
            config_path: None,
            shared_state: shared_state.clone(),
            api_keys: test_api_keys(),
            frontend: FrontendAssets::None,
        });

        let Json(initial) = health(State(state.clone())).await;
        assert_eq!(initial.status, "healthy");
        assert!(initial.device_conflicts.is_empty());

        let conflict = crate::ups::DeviceConflictProcess {
            pid: 987,
            process_name: "upowerd".to_string(),
            device_path: "/dev/usb/hiddev0".to_string(),
        };
        shared_state.set_device_conflicts(vec![conflict.clone()]);

        let Json(with_conflict) = health(State(state)).await;
        assert_eq!(with_conflict.status, "healthy");
        assert_eq!(with_conflict.device_conflicts, vec![conflict]);
    }

    #[test]
    fn output_shutdown_requires_separate_power_off_permission() {
        let denied = require_api_power_off(
            &AgentConfig::default(),
            &test_authenticated_key(WebKeyAccess::PowerOff),
        )
        .expect_err("power off should be disabled by default");
        assert_eq!(denied.status, StatusCode::FORBIDDEN);
        assert!(require_api_power_off(
            &AgentConfig {
                web_allow_power_off: true,
                ..AgentConfig::default()
            },
            &test_authenticated_key(WebKeyAccess::PowerOff),
        )
        .is_ok());
        assert!(require_api_power_off(
            &AgentConfig {
                web_allow_power_off: true,
                ..AgentConfig::default()
            },
            &test_authenticated_key(WebKeyAccess::Write),
        )
        .is_err());
    }

    #[test]
    fn writes_require_both_global_and_key_permission() {
        let writable_config = AgentConfig {
            web_allow_writes: true,
            ..AgentConfig::default()
        };
        let read_only = require_api_writes(
            &writable_config,
            &test_authenticated_key(WebKeyAccess::ReadOnly),
        )
        .expect_err("read-only key must not write");
        assert_eq!(read_only.status, StatusCode::FORBIDDEN);
        assert!(require_api_writes(
            &writable_config,
            &test_authenticated_key(WebKeyAccess::Write),
        )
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
        assert!(require_general_powerchute_write(schedule_setting).is_ok());
    }

    #[tokio::test]
    async fn powerchute_endpoints_return_not_found_for_non_usb_driver() {
        let state = Arc::new(ApiState {
            config_path: None,
            shared_state: SharedAgentState::new(AgentConfig {
                ups_driver: UpsDriverKind::Mock,
                ..AgentConfig::default()
            }),
            api_keys: test_api_keys(),
            frontend: FrontendAssets::None,
        });

        let err = list_settings(State(state.clone()))
            .await
            .expect_err("mock driver should return 404 on PowerChute settings");
        assert_eq!(err.status, StatusCode::NOT_FOUND);

        let err = shutdown_target(State(state))
            .await
            .expect_err("mock driver should return 404 on shutdown target");
        assert_eq!(err.status, StatusCode::NOT_FOUND);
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
            api_keys: test_api_keys(),
            frontend: FrontendAssets::None,
        });

        let Json(response) = write_general_config_setting(
            State(state),
            test_key(WebKeyAccess::Write),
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
                api_keys: test_api_keys(),
                frontend: FrontendAssets::None,
            })),
            test_key(WebKeyAccess::Write),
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
                api_keys: test_api_keys(),
                frontend: FrontendAssets::None,
            })),
            test_key(WebKeyAccess::Write),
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
                api_keys: test_api_keys(),
                frontend: FrontendAssets::None,
            })),
            test_key(WebKeyAccess::Write),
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
            api_keys: test_api_keys(),
            frontend: FrontendAssets::None,
        });

        let denied = create_energy_reset(State(state), test_key(WebKeyAccess::Write))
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
            api_keys: test_api_keys(),
            frontend: FrontendAssets::None,
        });

        let Json(response) = create_energy_reset(State(state), test_key(WebKeyAccess::Write))
            .await
            .expect("reset energy");
        assert_eq!(response.energy_kwh, 0.0);
    }

    #[test]
    fn general_config_settings_do_not_expose_dangerous_switches() {
        assert!(find_general_config_setting("shutdown.execute").is_none());
        assert!(find_general_config_setting("web.allow_writes").is_none());
        assert!(find_general_config_setting("web.allow_power_off").is_none());
        assert!(find_general_config_setting("web.static_dir").is_none());
        assert!(find_general_config_setting("ups.turn_off_on_shutdown").is_none());
    }

    #[test]
    fn general_config_rewrite_preserves_existing_file_shape() {
        let setting = find_general_config_setting("ups.low_battery_percent").unwrap();
        let next = rewrite_toml_setting(
            "[ups] # inline section comment\nlow_battery_percent = 15\n\n[web]\nallow_writes = true\n",
            setting,
            "30",
        );

        assert!(next.contains("[ups] # inline section comment\nlow_battery_percent = 30"));
        assert_eq!(next.matches("[ups]").count(), 1);
        assert!(next.contains("[web]\nallow_writes = true"));
        AgentConfig::from_toml_str(&next).expect("reparse rewritten config with comment");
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

    #[tokio::test]
    async fn directory_frontend_serves_assets_spa_fallback_and_protects_api() {
        let dir = temp_dir("frontend-dir");
        std::fs::create_dir_all(dir.join("assets")).expect("create assets dir");
        std::fs::write(
            dir.join("index.html"),
            "<!doctype html><div id=\"app\"></div>",
        )
        .expect("write index.html");
        std::fs::write(dir.join("openapc-logo.svg"), "<svg></svg>").expect("write logo");
        std::fs::write(dir.join("assets/app-123.js"), "console.log('ok');").expect("write bundle");

        let config = AgentConfig {
            web_enabled: true,
            web_static_dir: Some(dir.clone()),
            ..AgentConfig::default()
        };
        let frontend = FrontendAssets::from_config(&config).expect("directory frontend");
        let addr = spawn_test_router(config, frontend).await;

        let (status, head, body) = send_http_request(
            addr,
            "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert!(head
            .to_ascii_lowercase()
            .contains("content-type: text/html; charset=utf-8"));
        assert!(head
            .to_ascii_lowercase()
            .contains("cache-control: no-cache"));
        assert!(head
            .to_ascii_lowercase()
            .contains("x-content-type-options: nosniff"));
        assert_eq!(body, "<!doctype html><div id=\"app\"></div>");

        let (status, head, body) = send_http_request(
            addr,
            "HEAD / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert!(head.to_ascii_lowercase().contains("content-length: 35"));
        assert!(body.is_empty());

        let (status, head, body) = send_http_request(
            addr,
            "GET /assets/app-123.js HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert!(head
            .to_ascii_lowercase()
            .contains("content-type: text/javascript; charset=utf-8"));
        assert!(head
            .to_ascii_lowercase()
            .contains("cache-control: public, max-age=31536000, immutable"));
        assert_eq!(body, "console.log('ok');");

        let (status, _, body) = send_http_request(
            addr,
            "GET /settings/controls HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body, "<!doctype html><div id=\"app\"></div>");

        let (status, _, _) = send_http_request(
            addr,
            "GET /assets/missing.js HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 404);

        let (status, _, _) = send_http_request(
            addr,
            "GET /favicon.ico HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 404);

        let (status, _, _) = send_http_request(
            addr,
            "GET /%2e%2e/Cargo.toml HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 400);

        let (status, head, _) = send_http_request(
            addr,
            "POST /settings HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 405);
        assert!(head.to_ascii_lowercase().contains("allow: get, head"));

        let (status, head, body) = send_http_request(
            addr,
            "GET /api/v1/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 401);
        assert!(head
            .to_ascii_lowercase()
            .contains("content-type: application/json"));
        assert!(body.contains("missing or invalid bearer token"));

        let (status, head, body) = send_http_request(addr, "GET /api/v1/config HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nConnection: close\r\n\r\n").await;
        assert_eq!(status, 200);
        assert!(head
            .to_ascii_lowercase()
            .contains("content-type: application/json"));
        assert!(body.contains("\"ui_mode\":\"directory\""));

        let (status, head, body) = send_http_request(addr, "GET /api/v1/unknown HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nConnection: close\r\n\r\n").await;
        assert_eq!(status, 404);
        assert!(head
            .to_ascii_lowercase()
            .contains("content-type: application/json"));
        assert!(body.contains("API endpoint not found"));

        let (status, head, body) = send_http_request(
            addr,
            "GET /api/unknown HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 404);
        assert!(head
            .to_ascii_lowercase()
            .contains("content-type: application/json"));
        assert!(body.contains("API endpoint not found"));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn api_only_mode_keeps_non_api_paths_disabled() {
        let addr = spawn_test_router(AgentConfig::default(), FrontendAssets::None).await;

        let (status, _, _) = send_http_request(
            addr,
            "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 404);

        let (status, _, _) = send_http_request(
            addr,
            "GET /api/v1/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 401);

        let (status, _, body) = send_http_request(addr, "GET /api/v1/health HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nConnection: close\r\n\r\n").await;
        assert_eq!(status, 200);
        assert!(body.contains("\"service\":\"openapc\""));
    }

    #[test]
    fn static_dir_validation_requires_existing_directory_with_index_html() {
        let missing = temp_dir("missing-frontend");
        assert!(FrontendAssets::from_directory(&missing).is_err());

        let empty_dir = temp_dir("empty-frontend");
        std::fs::create_dir_all(&empty_dir).expect("create empty frontend dir");
        assert!(FrontendAssets::from_directory(&empty_dir).is_err());
        let _ = std::fs::remove_dir_all(empty_dir);
    }

    #[tokio::test]
    async fn spawn_api_server_serves_multiple_bind_addresses() {
        let token_path = temp_path("multi-bind-token", "token");
        std::fs::write(&token_path, "multi-bind-secret\n").expect("write token file");
        let config = AgentConfig {
            web_enabled: true,
            web_bind: "127.0.0.1:0, 127.0.0.1:0".to_string(),
            web_token_file: Some(token_path.clone()),
            ..AgentConfig::default()
        };
        let shared_state = SharedAgentState::new(config.clone());
        let addrs = spawn_api_server(&config, None, shared_state)
            .expect("spawn multi-bind API server")
            .expect("listening addresses");
        assert_eq!(addrs.len(), 2);
        assert_ne!(addrs[0], addrs[1]);

        for addr in addrs {
            let (status, _, body) = send_http_request(
                addr,
                "GET /api/v1/config HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer multi-bind-secret\r\nConnection: close\r\n\r\n",
            )
            .await;
            assert_eq!(status, 200);
            assert!(body.contains("\"binds\":[\"127.0.0.1:0\",\"127.0.0.1:0\"]"));
        }

        let _ = std::fs::remove_file(token_path);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn notify_test_endpoint_enforces_writes_and_reports_channel_results() {
        let mut config = AgentConfig {
            web_enabled: true,
            web_allow_writes: false,
            notify_webhooks: vec![crate::config::WebhookNotifyConfig {
                name: "secret-hook".to_string(),
                enabled: false,
                preset: crate::config::WebhookPreset::Bark,
                url: Some("https://api.day.app/SUPER_SECRET_DEVICE_KEY".to_string()),
                url_file: None,
                bearer_token: Some("SUPER_SECRET_TOKEN".to_string()),
                bearer_token_file: None,
                chat_id: None,
                card_url: None,
                headers: std::collections::BTreeMap::new(),
                proxy: None,
                proxy_file: None,
                events: crate::config::default_external_notify_events(),
                timeout_secs: Some(5),
                cooldown_secs: Some(60),
            }],
            notify_wecom_apps: vec![crate::config::WeComAppNotifyConfig {
                name: "secret-wecom-app".to_string(),
                enabled: false,
                corpid: "ww123456".to_string(),
                corpsecret: Some("SUPER_SECRET_CORPSECRET".to_string()),
                corpsecret_file: None,
                agentid: 1000002,
                msgtype: crate::config::WeComAppMsgType::Text,
                touser: None,
                toparty: None,
                totag: None,
                safe: false,
                enable_duplicate_check: false,
                duplicate_check_interval: None,
                card_url: None,
                api_base_url: None,
                proxy: None,
                proxy_file: None,
                events: crate::config::default_external_notify_events(),
                timeout_secs: Some(5),
                cooldown_secs: Some(60),
            }],
            notify_commands: vec![crate::config::CommandNotifyConfig {
                name: "ok-cmd".to_string(),
                enabled: true,
                program: "/bin/sh".to_string(),
                args: vec!["-c".to_string(), "exit 0".to_string()],
                events: crate::config::default_external_notify_events(),
                timeout_secs: Some(5),
                cooldown_secs: Some(0),
            }],
            ..AgentConfig::default()
        };

        let addr_ro = spawn_test_router(config.clone(), FrontendAssets::None).await;
        let (status, _, body) = send_http_request(
            addr_ro,
            "GET /api/v1/config HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("\"name\":\"secret-hook\""));
        assert!(body.contains("\"detail\":\"preset=bark\""));
        assert!(body.contains("\"name\":\"secret-wecom-app\""));
        assert!(body.contains("\"detail\":\"agentid=1000002 (text)\""));
        assert!(!body.contains("SUPER_SECRET_DEVICE_KEY"));
        assert!(!body.contains("SUPER_SECRET_TOKEN"));
        assert!(!body.contains("SUPER_SECRET_CORPSECRET"));

        let (status, _, _) = send_http_request(
            addr_ro,
            "POST /api/v1/notify/test HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 403);

        config.web_allow_writes = true;
        let addr_rw = spawn_test_router(config, FrontendAssets::None).await;
        let (status, _, body) = send_http_request(
            addr_rw,
            "POST /api/v1/notify/test HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("\"name\":\"ok-cmd\""));
        assert!(body.contains("\"ok\":true"));

        let payload = r#"{"channel":"missing"}"#;
        let (status, _, body) = send_http_request(
            addr_rw,
            &format!(
                "POST /api/v1/notify/test HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                payload.len(),
                payload
            ),
        )
        .await;
        assert_eq!(status, 404);
        assert!(body.contains("unknown notification channel"));
    }

    #[tokio::test]
    async fn notify_management_endpoints_crud_persist_and_preserve_secrets() {
        let config_path = temp_path("notify-mgmt", "toml");
        let backup_path = config_backup_path(&config_path);
        let initial_toml = "[ups]\ndriver = \"mock\"\n\n[notify]\nall = false\n\n[web]\nenabled = true\nallow_writes = true\n";
        std::fs::write(&config_path, initial_toml).expect("write initial toml");
        let config = AgentConfig::from_file(&config_path).expect("parse initial config");

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind listener");
        let addr = listener.local_addr().expect("listener addr");
        let shared_state = SharedAgentState::new(config);
        let state = Arc::new(ApiState {
            config_path: Some(config_path.clone()),
            shared_state: shared_state.clone(),
            api_keys: test_api_keys(),
            frontend: FrontendAssets::None,
        });
        tokio::spawn(async move {
            let _ = axum::serve(listener, api_router(state)).await;
        });

        let settings_body =
            r#"{"all":false,"hostname":"nas-lab","timeout_secs":12,"cooldown_secs":45}"#;
        let (status, _, body) = send_http_request(
            addr,
            &format!(
                "PUT /api/v1/notify/settings HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                settings_body.len(),
                settings_body
            ),
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("\"hostname\":\"nas-lab\""));
        assert!(body.contains("\"timeout_secs\":12"));

        let create_body = r#"{"name":"feishu","kind":"webhook","enabled":true,"events":["on_battery","online"],"webhook":{"preset":"feishu","url":"https://open.feishu.cn/open-apis/bot/v2/hook/secret-xyz"}}"#;
        let (status, _, body) = send_http_request(
            addr,
            &format!(
                "POST /api/v1/notify/channels HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                create_body.len(),
                create_body
            ),
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("\"name\":\"feishu\""));
        assert!(body.contains("\"url_preview\":\"https://open.feishu.cn/...\""));
        assert!(!body.contains("secret-xyz"));

        let cmd_body = r#"{"name":"evil","kind":"command","enabled":true}"#;
        let (status, _, _) = send_http_request(
            addr,
            &format!(
                "POST /api/v1/notify/channels HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                cmd_body.len(),
                cmd_body
            ),
        )
        .await;
        assert_eq!(status, 403);

        let update_body = r#"{"kind":"webhook","enabled":false,"events":["on_battery"],"cooldown_secs":15,"webhook":{"preset":"feishu"}}"#;
        let (status, _, body) = send_http_request(
            addr,
            &format!(
                "PUT /api/v1/notify/channels/feishu HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                update_body.len(),
                update_body
            ),
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("\"enabled\":false"));
        assert!(body.contains("\"url_configured\":true"));
        assert_eq!(
            shared_state.config().notify_webhooks[0].url.as_deref(),
            Some("https://open.feishu.cn/open-apis/bot/v2/hook/secret-xyz")
        );

        let reparsed = AgentConfig::from_file(&config_path).expect("reparse persisted toml");
        assert_eq!(reparsed.notify_hostname.as_deref(), Some("nas-lab"));
        assert_eq!(reparsed.notify_webhooks.len(), 1);
        assert!(!reparsed.notify_webhooks[0].enabled);

        let (status, _, body) = send_http_request(
            addr,
            "DELETE /api/v1/notify/channels/feishu HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("\"channels\":[]"));
        assert!(shared_state.config().notify_webhooks.is_empty());

        let create_wecom_app = r#"{"name":"wecom-ops","kind":"wecom_app","enabled":true,"events":["on_battery","online"],"wecom_app":{"corpid":"ww-api-corp","corpsecret":"api-corp-secret-xyz","agentid":1000009,"msgtype":"textcard","touser":"alice","card_url":"https://nas.example.com/ups","enable_duplicate_check":true,"duplicate_check_interval":120}}"#;
        let (status, _, body) = send_http_request(
            addr,
            &format!(
                "POST /api/v1/notify/channels HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                create_wecom_app.len(),
                create_wecom_app
            ),
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("\"name\":\"wecom-ops\""));
        assert!(body.contains("\"corpsecret_configured\":true"));
        assert!(!body.contains("api-corp-secret-xyz"));

        let update_wecom_app = r#"{"kind":"wecom_app","enabled":false,"events":["on_battery"],"wecom_app":{"corpid":"ww-api-corp","agentid":1000009,"msgtype":"text","touser":"alice","safe":true}}"#;
        let (status, _, body) = send_http_request(
            addr,
            &format!(
                "PUT /api/v1/notify/channels/wecom-ops HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                update_wecom_app.len(),
                update_wecom_app
            ),
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("\"enabled\":false"));
        assert!(body.contains("\"corpsecret_configured\":true"));
        assert!(!body.contains("api-corp-secret-xyz"));
        assert_eq!(
            shared_state.config().notify_wecom_apps[0]
                .corpsecret
                .as_deref(),
            Some("api-corp-secret-xyz")
        );

        let (status, _, body) = send_http_request(
            addr,
            "DELETE /api/v1/notify/channels/wecom-ops HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("\"channels\":[]"));
        assert!(shared_state.config().notify_wecom_apps.is_empty());

        let _ = std::fs::remove_file(config_path);
        let _ = std::fs::remove_file(backup_path);
    }

    #[tokio::test]
    async fn notify_management_endpoints_mask_and_preserve_socks5_proxy() {
        let config_path = temp_path("notify-proxy", "toml");
        let backup_path = config_backup_path(&config_path);
        let initial_toml = "[ups]\ndriver = \"mock\"\n\n[notify]\nall = false\n\n[web]\nenabled = true\nallow_writes = true\n";
        std::fs::write(&config_path, initial_toml).expect("write initial toml");
        let config = AgentConfig::from_file(&config_path).expect("parse initial config");

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind listener");
        let addr = listener.local_addr().expect("listener addr");
        let shared_state = SharedAgentState::new(config);
        let state = Arc::new(ApiState {
            config_path: Some(config_path.clone()),
            shared_state: shared_state.clone(),
            api_keys: test_api_keys(),
            frontend: FrontendAssets::None,
        });
        tokio::spawn(async move {
            let _ = axum::serve(listener, api_router(state)).await;
        });

        let settings_with_proxy = r#"{"all":false,"hostname":null,"timeout_secs":8,"cooldown_secs":60,"proxy":"socks5h://u1:super-proxy-pass@127.0.0.1:1080"}"#;
        let (status, _, body) = send_http_request(
            addr,
            &format!(
                "PUT /api/v1/notify/settings HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                settings_with_proxy.len(),
                settings_with_proxy
            ),
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("\"proxy_configured\":true"));
        assert!(body.contains("\"proxy_preview\":\"socks5h://***@127.0.0.1:1080\""));
        assert!(!body.contains("super-proxy-pass"));

        let (status, _, cfg_body) = send_http_request(
            addr,
            "GET /api/v1/config HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert!(cfg_body.contains("\"proxy\":\"socks5h://***@127.0.0.1:1080\""));
        assert!(!cfg_body.contains("super-proxy-pass"));

        // Updating timeout without proxy preserves existing proxy.
        let preserve_proxy =
            r#"{"all":false,"hostname":null,"timeout_secs":10,"cooldown_secs":60}"#;
        let (status, _, body) = send_http_request(
            addr,
            &format!(
                "PUT /api/v1/notify/settings HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                preserve_proxy.len(),
                preserve_proxy
            ),
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("\"proxy_configured\":true"));
        assert_eq!(
            shared_state.config().notify_proxy.as_deref(),
            Some("socks5h://u1:super-proxy-pass@127.0.0.1:1080")
        );

        let create_direct_channel = r#"{"name":"feishu-direct","kind":"webhook","enabled":true,"proxy":"direct","webhook":{"preset":"feishu","url":"https://open.feishu.cn/open-apis/bot/v2/hook/abc"}}"#;
        let (status, _, body) = send_http_request(
            addr,
            &format!(
                "POST /api/v1/notify/channels HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                create_direct_channel.len(),
                create_direct_channel
            ),
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("\"proxy_source\":\"direct\""));

        let clear_global = r#"{"all":false,"hostname":null,"timeout_secs":10,"cooldown_secs":60,"clear_proxy":true}"#;
        let (status, _, body) = send_http_request(
            addr,
            &format!(
                "PUT /api/v1/notify/settings HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                clear_global.len(),
                clear_global
            ),
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("\"proxy_configured\":false"));
        assert_eq!(shared_state.config().notify_proxy, None);

        let _ = std::fs::remove_file(config_path);
        let _ = std::fs::remove_file(backup_path);
    }

    #[tokio::test]
    async fn notify_management_endpoints_persist_to_separate_notifications_file_with_0600_mode() {
        let dir = temp_dir("notify-split-api");
        std::fs::create_dir_all(&dir).expect("create split test dir");
        let main_path = dir.join("openapc.toml");
        let notify_path = dir.join("notifications.toml");
        let main_original = "[ups]\ndriver = \"mock\"\n\n[notify]\nall = false\nconfig_file = \"notifications.toml\"\n\n[web]\nenabled = true\nallow_writes = true\n";
        std::fs::write(&main_path, main_original).expect("write main config");

        let config = AgentConfig::from_file(&main_path).expect("load split config");
        let shared_state = SharedAgentState::new(config);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test listener");
        let addr = listener.local_addr().expect("listener addr");
        let state = Arc::new(ApiState {
            config_path: Some(main_path.clone()),
            shared_state: shared_state.clone(),
            api_keys: test_api_keys(),
            frontend: FrontendAssets::default_without_directory(),
        });
        tokio::spawn(async move {
            let _ = axum::serve(listener, api_router(state)).await;
        });

        let (status, _, body) = send_http_request(
            addr,
            "GET /api/v1/notify/config HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("notifications.toml"));

        // Updating external defaults without changing `all` writes notifications.toml (0600)
        // and leaves openapc.toml completely untouched.
        let settings_body =
            r#"{"all":false,"hostname":"split-nas","timeout_secs":12,"cooldown_secs":45}"#;
        let (status, _, _) = send_http_request(
            addr,
            &format!(
                "PUT /api/v1/notify/settings HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                settings_body.len(),
                settings_body
            ),
        )
        .await;
        assert_eq!(status, 200);
        assert!(notify_path.exists());
        assert!(!config_backup_path(&main_path).exists());
        assert_eq!(
            std::fs::read_to_string(&main_path).expect("read main"),
            main_original
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&notify_path)
                .expect("notify metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Creating a channel writes ONLY to notifications.toml (and keeps 0600 on file + .bak).
        let create_body = r#"{"name":"feishu","kind":"webhook","enabled":true,"events":["on_battery","online"],"webhook":{"preset":"feishu","url":"https://open.feishu.cn/open-apis/bot/v2/hook/split-secret"}}"#;
        let (status, _, body) = send_http_request(
            addr,
            &format!(
                "POST /api/v1/notify/channels HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                create_body.len(),
                create_body
            ),
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("\"name\":\"feishu\""));
        assert!(!config_backup_path(&main_path).exists());
        assert!(config_backup_path(&notify_path).exists());
        let notify_contents = std::fs::read_to_string(&notify_path).expect("read notify file");
        assert!(notify_contents.contains("[[webhooks]]"));
        assert!(!notify_contents.contains("[[notify.webhooks]]"));
        assert!(notify_contents.contains("split-secret"));
        assert!(!std::fs::read_to_string(&main_path)
            .expect("read main again")
            .contains("split-secret"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for file in [&notify_path, &config_backup_path(&notify_path)] {
                let mode = std::fs::metadata(file)
                    .expect("file metadata")
                    .permissions()
                    .mode()
                    & 0o777;
                assert_eq!(mode, 0o600);
            }
        }

        // Changing `all` updates openapc.toml without disturbing notifications.toml channels.
        let toggle_all_body =
            r#"{"all":true,"hostname":"split-nas","timeout_secs":12,"cooldown_secs":45}"#;
        let (status, _, _) = send_http_request(
            addr,
            &format!(
                "PUT /api/v1/notify/settings HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                toggle_all_body.len(),
                toggle_all_body
            ),
        )
        .await;
        assert_eq!(status, 200);

        let reloaded = AgentConfig::from_file(&main_path).expect("reload split config");
        assert!(reloaded.notify_all);
        assert_eq!(reloaded.notify_hostname.as_deref(), Some("split-nas"));
        assert_eq!(reloaded.notify_timeout_secs, 12);
        assert_eq!(reloaded.notify_cooldown_secs, 45);
        assert_eq!(reloaded.notify_webhooks.len(), 1);
        assert_eq!(
            reloaded.notify_webhooks[0].url.as_deref(),
            Some("https://open.feishu.cn/open-apis/bot/v2/hook/split-secret")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "embedded-ui")]
    #[tokio::test]
    async fn embedded_frontend_serves_built_ui_and_directory_overrides_it() {
        let config = AgentConfig {
            web_enabled: true,
            ..AgentConfig::default()
        };
        let frontend = FrontendAssets::from_config(&config).expect("embedded frontend");
        let addr = spawn_test_router(config, frontend).await;

        let (status, head, body) = send_http_request(
            addr,
            "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert!(head
            .to_ascii_lowercase()
            .contains("content-type: text/html; charset=utf-8"));
        assert!(body.to_ascii_lowercase().contains("<!doctype html>"));

        let (status, _, body) = send_http_request(
            addr,
            "GET /events HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.to_ascii_lowercase().contains("<!doctype html>"));

        let (status, _, _) = send_http_request(addr, "GET /assets/does-not-exist.js HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").await;
        assert_eq!(status, 404);

        let (status, _, body) = send_http_request(addr, "GET /api/v1/config HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nConnection: close\r\n\r\n").await;
        assert_eq!(status, 200);
        assert!(body.contains("\"ui_mode\":\"embedded\""));

        let override_dir = temp_dir("override-frontend");
        std::fs::create_dir_all(&override_dir).expect("create override dir");
        std::fs::write(override_dir.join("index.html"), "<html>override</html>")
            .expect("write override index");
        let override_config = AgentConfig {
            web_enabled: true,
            web_static_dir: Some(override_dir.clone()),
            ..AgentConfig::default()
        };
        let override_frontend =
            FrontendAssets::from_config(&override_config).expect("override directory frontend");
        let override_addr = spawn_test_router(override_config, override_frontend).await;

        let (status, _, body) = send_http_request(
            override_addr,
            "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body, "<html>override</html>");
        let _ = std::fs::remove_dir_all(override_dir);
    }

    #[cfg(feature = "embedded-ui")]
    #[tokio::test]
    async fn embedded_frontend_negotiates_gzip_and_etag() {
        use flate2::read::GzDecoder;
        use std::io::Read;

        let config = AgentConfig {
            web_enabled: true,
            ..AgentConfig::default()
        };
        let frontend = FrontendAssets::from_config(&config).expect("embedded frontend");
        let addr = spawn_test_router(config, frontend).await;

        let (status, head, raw_body) = send_http_request_raw(
            addr,
            "GET / HTTP/1.1\r\nHost: localhost\r\nAccept-Encoding: gzip\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        let lower_head = head.to_ascii_lowercase();
        assert!(lower_head.contains("content-encoding: gzip"));
        assert!(lower_head.contains("vary: accept-encoding"));
        let etag = extract_header(&head, "etag").expect("ETag header on embedded UI response");

        let mut decoder = GzDecoder::new(&raw_body[..]);
        let mut html = String::new();
        decoder
            .read_to_string(&mut html)
            .expect("valid gzip payload for embedded index.html");
        assert!(html.to_ascii_lowercase().contains("<!doctype html>"));

        let not_modified_req = format!(
            "GET / HTTP/1.1\r\nHost: localhost\r\nAccept-Encoding: gzip\r\nIf-None-Match: {etag}\r\nConnection: close\r\n\r\n"
        );
        let (status, _, cached_body) = send_http_request_raw(addr, &not_modified_req).await;
        assert_eq!(status, 304);
        assert!(cached_body.is_empty());
    }

    #[tokio::test]
    async fn directory_frontend_negotiates_precompressed_sidecars_and_etag() {
        let dir = temp_dir("compressed-dir-frontend");
        std::fs::create_dir_all(dir.join("assets")).expect("create dir frontend");
        std::fs::write(dir.join("index.html"), "<html>dir-ui</html>").expect("write index");
        std::fs::write(dir.join("assets/app.js"), "console.log('raw');").expect("write raw js");
        std::fs::write(dir.join("assets/app.js.gz"), b"fake-gz-bytes").expect("write gz sidecar");
        std::fs::write(dir.join("assets/app.js.br"), b"fake-br-bytes").expect("write br sidecar");

        let config = AgentConfig {
            web_enabled: true,
            web_static_dir: Some(dir.clone()),
            ..AgentConfig::default()
        };
        let frontend = FrontendAssets::from_config(&config).expect("directory frontend");
        let addr = spawn_test_router(config, frontend).await;

        let (status, head, body) = send_http_request_raw(
            addr,
            "GET /assets/app.js HTTP/1.1\r\nHost: localhost\r\nAccept-Encoding: gzip, br\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert!(head.to_ascii_lowercase().contains("content-encoding: br"));
        assert!(head.to_ascii_lowercase().contains("vary: accept-encoding"));
        assert_eq!(body, b"fake-br-bytes");
        let br_etag = extract_header(&head, "etag").expect("ETag header on br response");

        let (status, head, body) = send_http_request_raw(
            addr,
            "GET /assets/app.js HTTP/1.1\r\nHost: localhost\r\nAccept-Encoding: gzip\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert!(head.to_ascii_lowercase().contains("content-encoding: gzip"));
        assert_eq!(body, b"fake-gz-bytes");

        let (status, head, body) = send_http_request_raw(
            addr,
            "GET /assets/app.js HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert!(!head.to_ascii_lowercase().contains("content-encoding:"));
        assert_eq!(body, b"console.log('raw');");

        let not_modified_req = format!(
            "GET /assets/app.js HTTP/1.1\r\nHost: localhost\r\nAccept-Encoding: gzip, br\r\nIf-None-Match: {br_etag}\r\nConnection: close\r\n\r\n"
        );
        let (status, _, cached_body) = send_http_request_raw(addr, &not_modified_req).await;
        assert_eq!(status, 304);
        assert!(cached_body.is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn history_endpoint_supports_incremental_since_secs_filter() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(1000);
        let history_path = temp_path("incremental-history", "jsonl");
        let lines = format!(
            "{}\n{}\n{}\n",
            serde_json::json!({
                "timestamp_secs": now - 20,
                "battery_capacity_percent": 90,
                "runtime_remaining_secs": 1800,
                "load_percent": 20,
                "line_state": "online"
            }),
            serde_json::json!({
                "timestamp_secs": now - 10,
                "battery_capacity_percent": 89,
                "runtime_remaining_secs": 1750,
                "load_percent": 22,
                "line_state": "online"
            }),
            serde_json::json!({
                "timestamp_secs": now - 5,
                "battery_capacity_percent": 88,
                "runtime_remaining_secs": 1700,
                "load_percent": 24,
                "line_state": "online"
            }),
        );
        std::fs::write(&history_path, lines).expect("write history fixture");

        let shared_state = SharedAgentState::new(AgentConfig::default());
        assert_eq!(
            shared_state
                .load_history_from_file(&history_path)
                .expect("load history fixture"),
            3
        );
        let state = Arc::new(ApiState {
            config_path: None,
            shared_state,
            api_keys: test_api_keys(),
            frontend: FrontendAssets::None,
        });

        let Json(all) = history(
            State(state.clone()),
            Query(super::ups_routes::HistoryQuery {
                since_secs: None,
                limit: None,
            }),
        )
        .await;
        assert_eq!(all.points.len(), 3);

        let Json(incremental) = history(
            State(state),
            Query(super::ups_routes::HistoryQuery {
                since_secs: Some(now - 10),
                limit: None,
            }),
        )
        .await;
        assert_eq!(incremental.points.len(), 2);
        let serialized = serde_json::to_string(&incremental).expect("serialize incremental");
        assert!(!serialized.contains(&(now - 20).to_string()));
        assert!(serialized.contains(&(now - 10).to_string()));
        assert!(serialized.contains(&(now - 5).to_string()));

        let _ = std::fs::remove_file(history_path);
    }

    #[tokio::test]
    async fn stream_endpoint_requires_auth_sets_sse_headers_and_pushes_updates() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let (addr, shared_state) =
            spawn_test_router_with_state(AgentConfig::default(), FrontendAssets::None).await;

        let (status, _, _) = send_http_request(
            addr,
            "GET /api/v1/stream HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 401);

        let mut stream = tokio::net::TcpStream::connect(addr)
            .await
            .expect("connect SSE test server");
        stream
            .write_all(
                b"GET /api/v1/stream HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer test\r\nAccept: text/event-stream\r\n\r\n",
            )
            .await
            .expect("write SSE request");

        let mut buffer = String::new();
        let mut chunk = [0_u8; 4096];
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !buffer.contains("\r\n\r\n") {
                let read = stream.read(&mut chunk).await.expect("read SSE headers");
                assert!(read > 0, "SSE connection closed before headers");
                buffer.push_str(&String::from_utf8_lossy(&chunk[..read]));
            }
        })
        .await
        .expect("timed out waiting for SSE response headers");

        let (head, _) = buffer.split_once("\r\n\r\n").expect("SSE header separator");
        let lower_head = head.to_ascii_lowercase();
        assert!(head.starts_with("HTTP/1.1 200"));
        assert!(lower_head.contains("content-type: text/event-stream"));
        assert!(lower_head.contains("cache-control: no-cache"));
        assert!(lower_head.contains("x-accel-buffering: no"));

        shared_state.set_snapshot(
            "mock",
            &UpsSnapshot {
                line_state: LineState::Online,
                battery_capacity_percent: Some(88),
                ..UpsSnapshot::default()
            },
        );
        shared_state
            .event_history()
            .push(Event::new(EventKind::Info, "stream test event"));
        shared_state
            .replace_config(AgentConfig {
                poll_interval_secs: 7,
                ..AgentConfig::default()
            })
            .expect("update config");

        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !(buffer.contains("event: snapshot")
                && buffer.contains("event: events")
                && buffer.contains("event: config"))
            {
                let read = stream.read(&mut chunk).await.expect("read SSE frames");
                assert!(read > 0, "SSE connection closed unexpectedly");
                buffer.push_str(&String::from_utf8_lossy(&chunk[..read]));
            }
        })
        .await
        .expect("timed out waiting for SSE updates");

        assert!(buffer.contains("\"battery_capacity_percent\":88"));
        assert!(buffer.contains("\"history_point\":"));
        assert!(buffer.contains("\"kind\":\"added\""));
        assert!(buffer.contains("stream test event"));
        assert!(buffer.contains("\"poll_interval_secs\":7"));
    }

    async fn spawn_test_router(config: AgentConfig, frontend: FrontendAssets) -> SocketAddr {
        spawn_test_router_with_state(config, frontend).await.0
    }

    async fn spawn_test_router_with_state(
        config: AgentConfig,
        frontend: FrontendAssets,
    ) -> (SocketAddr, SharedAgentState) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test listener");
        let addr = listener.local_addr().expect("listener addr");
        let shared_state = SharedAgentState::new(config);
        let state = Arc::new(ApiState {
            config_path: None,
            shared_state: shared_state.clone(),
            api_keys: test_api_keys(),
            frontend,
        });
        tokio::spawn(async move {
            let _ = axum::serve(listener, api_router(state)).await;
        });
        (addr, shared_state)
    }

    async fn send_http_request(addr: SocketAddr, request: &str) -> (u16, String, String) {
        let (status, head, body) = send_http_request_raw(addr, request).await;
        (status, head, String::from_utf8_lossy(&body).into_owned())
    }

    async fn send_http_request_raw(addr: SocketAddr, request: &str) -> (u16, String, Vec<u8>) {
        let request = request.to_string();
        tokio::task::spawn_blocking(move || {
            use std::io::{Read, Write};
            let mut stream = std::net::TcpStream::connect(addr).expect("connect test server");
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .expect("set read timeout");
            stream
                .write_all(request.as_bytes())
                .expect("write HTTP request");
            let mut raw = Vec::new();
            stream.read_to_end(&mut raw).expect("read HTTP response");
            let header_end = raw
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .expect("HTTP header/body separator");
            let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
            let body = raw[header_end + 4..].to_vec();
            let status = head
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|code| code.parse::<u16>().ok())
                .expect("HTTP status code");
            (status, head, body)
        })
        .await
        .expect("join HTTP client task")
    }

    fn extract_header(head: &str, name: &str) -> Option<String> {
        let prefix = format!("{}:", name.to_ascii_lowercase());
        head.lines().find_map(|line| {
            let trimmed = line.trim();
            if trimmed.to_ascii_lowercase().starts_with(&prefix) {
                Some(trimmed[prefix.len()..].trim().to_string())
            } else {
                None
            }
        })
    }

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("openapc-{name}-{}-{nanos}", std::process::id()))
    }

    fn test_api_keys() -> Arc<[ApiKey]> {
        vec![ApiKey::new(
            "test",
            "test".to_string(),
            WebKeyAccess::PowerOff,
        )]
        .into()
    }

    fn test_authenticated_key(access: WebKeyAccess) -> AuthenticatedKey {
        AuthenticatedKey::for_test(access)
    }

    fn test_key(access: WebKeyAccess) -> Extension<AuthenticatedKey> {
        Extension(test_authenticated_key(access))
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
