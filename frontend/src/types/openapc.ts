export type LineState = 'online' | 'on_battery' | 'unknown'

export interface UpsSnapshot {
  line_state: LineState
  battery_capacity_percent: number | null
  battery_voltage_volts: number | null
  runtime_remaining_secs: number | null
  load_percent: number | null
  energy_kwh: number | null
  model: string | null
  serial: string | null
  raw_status: string | null
}

export interface HistoryPoint {
  timestamp_secs: number
  battery_capacity_percent: number | null
  runtime_remaining_secs: number | null
  load_percent: number | null
  line_state: LineState
}

export interface HistoryResponse {
  points: HistoryPoint[]
}

export type LiveTransport = 'idle' | 'sse' | 'polling' | 'paused'

export interface StreamSnapshotPayload {
  health: HealthResponse
  snapshot: SnapshotResponse | null
  history_point: HistoryPoint | null
}

export interface StreamHealthPayload {
  health: HealthResponse
}

export type StreamEventsPayload =
  | { kind: 'added', event: EventResponse }
  | { kind: 'read_changed', id: string, read: boolean }
  | { kind: 'all_read' }
  | { kind: 'deleted', id: string }
  | { kind: 'cleared' }

export interface StreamConfigPayload {
  config: ConfigResponse
}

export interface EnergyResetResponse {
  energy_kwh: number
}

export type EventSeverity = 'success' | 'warning' | 'error' | 'neutral'

export interface EventResponse {
  id: string
  read: boolean
  timestamp_secs: number
  kind: string
  severity: EventSeverity
  message: string
}

export interface EventsResponse {
  events: EventResponse[]
}

export interface EventActionResponse {
  id: string | null
  read: boolean | null
  deleted: boolean | null
  count: number | null
}

export interface DeviceConflictProcess {
  pid: number
  process_name: string
  device_path: string
}

export interface HealthResponse {
  service: string
  version: string
  api_version: string
  status: 'starting' | 'healthy' | 'degraded' | 'stale'
  driver: string | null
  line_state: LineState | null
  latest_snapshot_timestamp_secs: number | null
  last_successful_snapshot_timestamp_secs: number | null
  snapshot_age_secs: number | null
  stale_after_secs: number
  device_conflicts?: DeviceConflictProcess[]
}

export type WebKeyAccess = 'read-only' | 'write' | 'power-off'

export interface AuthSessionResponse {
  key_name: string
  access: WebKeyAccess
  can_read: boolean
  can_write: boolean
  can_power_off: boolean
}

export type ShutdownStatusKind = 'idle' | 'pending' | 'started'

export interface ShutdownStatusResponse {
  kind: ShutdownStatusKind
  scheduled_at_secs: number | null
  due_at_secs: number | null
  total_delay_secs: number | null
}

export type RuntimeCalibrationStatusKind = 'idle' | 'running' | 'finished' | 'aborted' | 'failed'

export interface RuntimeCalibrationStatusResponse {
  kind: RuntimeCalibrationStatusKind
  started_at_secs: number | null
  finished_at_secs: number | null
  updated_at_secs: number | null
  status_value: number | null
  status: string | null
}

export interface SnapshotResponse {
  driver: string
  timestamp_secs: number
  snapshot: UpsSnapshot
  shutdown_status: ShutdownStatusResponse
  runtime_calibration_status: RuntimeCalibrationStatusResponse
}

export interface ConfigResponse {
  agent: {
    poll_interval_secs: number
  }
  history: {
    retention_hours: number
    log_file: string | null
  }
  ups: {
    driver: string
    low_runtime_secs: number
    low_battery_percent: number
    output_load_threshold_percent: number
    turn_off_on_shutdown: boolean
    turn_off_delay_secs: number
    mock_state_file: string | null
    serial_port: string | null
    serial_baud_rate: number | null
    usb_device: string | null
    usb_report_id: number
    usb_report_size: number
  }
  shutdown: {
    execute: boolean
    delay_secs: number
    grace_secs: number
  }
  notify: {
    all: boolean
    config_file?: string | null
    hostname?: string | null
    timeout_secs?: number
    cooldown_secs?: number
    proxy?: string | null
    channels?: NotifyChannelConfigResponse[]
  }
  web: {
    enabled: boolean
    bind: string
    binds?: string[]
    ui_mode?: 'directory' | 'embedded' | 'disabled'
    static_dir?: string | null
    token_configured: boolean
    allow_writes: boolean
    allow_power_off: boolean
  }
}

export interface GeneralConfigSettingResponse {
  name: string
  section: string
  key: string
  label: string
  description: string
  value_kind: string
  unit: string | null
  minimum: number | null
  maximum: number | null
  step: number | null
  value: string
  decoded: string
  writable: boolean
}

export interface GeneralConfigSettingsResponse {
  settings: GeneralConfigSettingResponse[]
}

export interface GeneralConfigWriteResponse {
  name: string
  input: string
  value: string
  decoded: string
  persisted: boolean
}

export interface SettingResponse {
  name: string
  target: string
  domain: string
  access: string
  risk: string
  openapc: string
  value_kind: string
  unit: string | null
  allowed_values: string | null
  minimum: number | null
  maximum: number | null
  step: number | null
  general_write: boolean
  available: boolean
  value: number | null
  decoded: string | null
  error: string | null
}

export interface SettingsListResponse {
  settings: SettingResponse[]
}

export interface SettingWriteResponse {
  name: string
  target: string
  input: string
  written: number
  current: number
  decoded: string
}

export interface ShutdownTargetResponse {
  target: string
  current: number | null
}

export interface OutputShutdownResponse {
  target: string
  delay_secs: number
  written: number
  current: number | null
}

export interface TestCommandResponse {
  command: string
  target: string
  written: number
  current: number | null
  status: string
}

export interface NotifyChannelConfigResponse {
  name: string
  kind: 'webhook' | 'wecom_app' | 'command' | 'email'
  enabled: boolean
  detail: string
  events: string[]
  cooldown_secs: number
}

export interface NotifyChannelDeliveryResult {
  name: string
  kind: 'webhook' | 'wecom_app' | 'command' | 'email'
  ok: boolean
  error: string | null
  duration_ms: number
}

export interface NotifyTestResponse {
  results: NotifyChannelDeliveryResult[]
}

export interface WebhookChannelDetailResponse {
  preset: string
  url_configured: boolean
  url_source: 'inline' | 'file' | 'none'
  url_file: string | null
  url_preview: string | null
  bearer_token_configured: boolean
  bearer_token_file: string | null
  chat_id: string | null
  card_url: string | null
  header_names: string[]
}

export interface WeComAppChannelDetailResponse {
  corpid: string
  corpsecret_configured: boolean
  corpsecret_source: 'inline' | 'file' | 'none'
  corpsecret_file: string | null
  agentid: number
  msgtype: string
  touser: string | null
  toparty: string | null
  totag: string | null
  effective_touser: string | null
  safe: boolean
  enable_duplicate_check: boolean
  duplicate_check_interval: number | null
  card_url: string | null
  api_base_url: string | null
}

export interface CommandChannelDetailResponse {
  program: string
  args_count: number
}

export interface EmailChannelDetailResponse {
  host: string
  port: number | null
  effective_port: number
  security: 'starttls' | 'tls' | 'none'
  username: string | null
  password_configured: boolean
  password_file: string | null
  from: string
  to: string[]
  subject_prefix: string | null
}

export interface NotifyChannelDetailResponse {
  name: string
  kind: 'webhook' | 'wecom_app' | 'command' | 'email'
  enabled: boolean
  editable: boolean
  detail: string
  events: string[]
  timeout_secs: number | null
  cooldown_secs: number | null
  effective_cooldown_secs: number
  proxy_configured?: boolean
  proxy_source?: 'inline' | 'file' | 'direct' | 'none'
  proxy_file?: string | null
  proxy_preview?: string | null
  webhook: WebhookChannelDetailResponse | null
  wecom_app: WeComAppChannelDetailResponse | null
  command: CommandChannelDetailResponse | null
  email: EmailChannelDetailResponse | null
}

export interface NotifyManagementResponse {
  all: boolean
  config_file?: string | null
  hostname: string | null
  effective_hostname: string
  timeout_secs: number
  cooldown_secs: number
  proxy_configured?: boolean
  proxy_source?: 'inline' | 'file' | 'none'
  proxy_file?: string | null
  proxy_preview?: string | null
  persisted: boolean
  available_events: string[]
  default_events: string[]
  webhook_presets: string[]
  wecom_app_msgtypes?: string[]
  email_securities: string[]
  channels: NotifyChannelDetailResponse[]
}

export interface NotifySettingsUpdateRequest {
  all: boolean
  hostname: string | null
  timeout_secs: number
  cooldown_secs: number
  proxy?: string
  clear_proxy?: boolean
}

export interface NotifyChannelUpsertRequest {
  name?: string
  kind: 'webhook' | 'wecom_app' | 'email'
  enabled: boolean
  events: string[]
  timeout_secs: number | null
  cooldown_secs: number | null
  proxy?: string
  clear_proxy?: boolean
  webhook?: {
    preset: string
    url?: string
    url_file?: string
    bearer_token?: string
    bearer_token_file?: string
    clear_bearer_token?: boolean
    chat_id?: string
    card_url?: string
  }
  wecom_app?: {
    corpid: string
    corpsecret?: string
    corpsecret_file?: string
    clear_corpsecret?: boolean
    agentid: number
    msgtype: string
    touser?: string
    toparty?: string
    totag?: string
    safe?: boolean
    enable_duplicate_check?: boolean
    duplicate_check_interval?: number | null
    card_url?: string
    api_base_url?: string
  }
  email?: {
    host: string
    port: number | null
    security: string
    username?: string
    password?: string
    password_file?: string
    clear_password?: boolean
    from: string
    to: string[]
    subject_prefix?: string
  }
}
