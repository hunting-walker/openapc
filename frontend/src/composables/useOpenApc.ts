import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { createSharedComposable } from '@vueuse/core'

import { ApiError, OpenApcApi } from '../api'
import type {
  ConfigResponse,
  EventActionResponse,
  EnergyResetResponse,
  EventResponse,
  EventsResponse,
  GeneralConfigSettingResponse,
  GeneralConfigSettingsResponse,
  GeneralConfigWriteResponse,
  HealthResponse,
  HistoryResponse,
  OutputShutdownResponse,
  SettingResponse,
  SettingsListResponse,
  SettingWriteResponse,
  ShutdownTargetResponse,
  SnapshotResponse,
  TestCommandResponse,
  UpsSnapshot,
  LineState
} from '../types/openapc'

export type SettingFilter = 'all' | 'available' | 'writable' | 'command' | 'unavailable'
export type SettingSort = 'name' | 'domain' | 'access' | 'value'
export type EventFilter = 'all' | 'attention' | 'error' | 'warning' | 'success' | 'neutral'
export type EventWindow = 'all' | '1h' | '6h' | '24h' | '7d'
export type EventKindFilter = 'all' | 'power' | 'battery' | 'runtime' | 'load' | 'shutdown' | 'communication' | 'info'
export type UiColor = 'primary' | 'secondary' | 'success' | 'info' | 'warning' | 'error' | 'neutral'

export type EventReadFilter = 'all' | 'unread' | 'read'

interface SettingDomainMeta {
  label: string
  icon: string
  description: string
}

interface SettingNameMeta {
  label: string
  description: string
}

interface DashboardBanner {
  key: string
  title: string
  detail: string
  icon: string
  tone: UiColor
}

export interface AllowedSettingValue {
  value: string
  label: string
}

const settingDomainOrder = [
  'power-control',
  'diagnostic',
  'input',
  'output',
  'battery',
  'state',
  'ui',
  'identity',
  'other'
]

const settingDomainMeta: Record<string, SettingDomainMeta> = {
  'power-control': {
    label: 'Power control',
    icon: 'i-lucide-power',
    description: 'Shutdown, reboot, startup, and output transfer commands.'
  },
  diagnostic: {
    label: 'Diagnostics',
    icon: 'i-lucide-stethoscope',
    description: 'Self-test command state and automatic test scheduling.'
  },
  input: {
    label: 'Input quality',
    icon: 'i-lucide-plug-zap',
    description: 'Transfer thresholds, input voltage, frequency, and sensitivity.'
  },
  output: {
    label: 'Output load',
    icon: 'i-lucide-gauge',
    description: 'Output voltage, current, frequency, load, and delay settings.'
  },
  battery: {
    label: 'Battery health',
    icon: 'i-lucide-battery-medium',
    description: 'Capacity, runtime, battery packs, temperature, and replacement signals.'
  },
  state: {
    label: 'UPS state',
    icon: 'i-lucide-activity',
    description: 'AC presence, discharge, overload, and vendor status flags.'
  },
  ui: {
    label: 'Audible alarm',
    icon: 'i-lucide-volume-2',
    description: 'UPS alarm behavior exposed by the PowerChute model.'
  },
  identity: {
    label: 'Identity',
    icon: 'i-lucide-id-card',
    description: 'Manufacturer, product, serial number, and UPS name.'
  },
  other: {
    label: 'Other',
    icon: 'i-lucide-ellipsis',
    description: 'Known PowerChute HID points without a narrower category.'
  }
}

const settingNameMeta: Record<string, SettingNameMeta> = {
  BATTERY_CAPACITY: {
    label: 'Battery capacity',
    description: 'Current battery charge reported by the UPS.'
  },
  RUNTIME_REMAINING: {
    label: 'Runtime remaining',
    description: 'Estimated battery runtime at the current output load.'
  },
  PERCENT_LOAD: {
    label: 'Output load',
    description: 'Current output load as a percentage of UPS capacity.'
  },
  INPUT_HI_VOLTAGE_XFER: {
    label: 'High transfer voltage',
    description: 'Upper input voltage threshold that triggers battery transfer.'
  },
  INPUT_LOW_VOLTAGE_XFER: {
    label: 'Low transfer voltage',
    description: 'Lower input voltage threshold that triggers battery transfer.'
  },
  APC_TRANSFER_SENSITIVITY: {
    label: 'Transfer sensitivity',
    description: 'How aggressively the UPS transfers to battery on input disturbances.'
  },
  AUDIBLE_ALARM_CONTROL: {
    label: 'Audible alarm',
    description: 'Controls whether the UPS audible alarm is enabled.'
  },
  APC_TEST_SCHEDULE: {
    label: 'Self-test schedule',
    description: 'Automatic battery self-test schedule.'
  },
  TEST: {
    label: 'Test command',
    description: 'Battery self-test and runtime calibration command/status field.'
  },
  APC_SHUTDOWN_DELAY: {
    label: 'Shutdown delay',
    description: 'PowerChute shutdown delay held by the UPS.'
  },
  APCGENERAL_APC_SHUTDOWN_AFTER_DELAY: {
    label: 'Shutdown after delay',
    description: 'Vendor command used to schedule delayed UPS output shutdown.'
  },
  OUTPUT_DELAY_BEFORE_SHUTDOWN: {
    label: 'Output shutdown delay',
    description: 'Delay before UPS output turns off.'
  },
  APC_DELAY_BEFORE_TURN_ON: {
    label: 'Turn-on delay',
    description: 'Delay before UPS output is restored after a shutdown.'
  },
  OUTPUT_DELAY_BEFORE_STARTUP: {
    label: 'Output startup delay',
    description: 'Standard HID startup delay for output restoration.'
  },
  NEEDS_REPLACEMENT: {
    label: 'Battery replacement',
    description: 'UPS flag indicating whether the battery should be replaced.'
  },
  AC_PRESENT: {
    label: 'AC present',
    description: 'Input utility power presence.'
  },
  DISCHARGING: {
    label: 'Discharging',
    description: 'UPS is currently drawing energy from the battery.'
  },
  OVERLOAD: {
    label: 'Overload',
    description: 'UPS output overload state.'
  }
}

const highlightedSettingNames = [
  'BATTERY_CAPACITY',
  'RUNTIME_REMAINING',
  'PERCENT_LOAD',
  'INPUT_HI_VOLTAGE_XFER',
  'INPUT_LOW_VOLTAGE_XFER',
  'APC_TRANSFER_SENSITIVITY',
  'AUDIBLE_ALARM_CONTROL'
]

const _useOpenApc = () => {
  const token = ref(sessionStorage.getItem('openapc.token') ?? '')
  const tokenDraft = ref(token.value)
  const apiBase = ref(sessionStorage.getItem('openapc.apiBase') ?? '')
  const apiBaseDraft = ref(apiBase.value)
  const loading = ref(false)
  const error = ref('')
  const eventsError = ref('')
  const settingsError = ref('')
  const targetError = ref('')
  const actionResult = ref('')
  const lastRefreshAt = ref<number | null>(null)
  const nowMs = ref(Date.now())
  const autoRefresh = ref(sessionStorage.getItem('openapc.autoRefresh') !== 'false')

  const health = ref<HealthResponse | null>(null)
  const snapshotResponse = ref<SnapshotResponse | null>(null)
  const config = ref<ConfigResponse | null>(null)
  const generalConfigSettings = ref<GeneralConfigSettingResponse[]>([])
  const settings = ref<SettingResponse[]>([])
  const generalConfigDrafts = ref<Record<string, string>>({})
  const settingDrafts = ref<Record<string, string>>({})
  const selectedSetting = ref<SettingResponse | null>(null)
  const shutdownTarget = ref<ShutdownTargetResponse | null>(null)
  const history = ref<HistoryResponse | null>(null)
  const events = ref<EventResponse[]>([])

  const settingsQuery = ref('')
  const settingsFilter = ref<SettingFilter>('all')
  const selectedSettingDomain = ref('all')
  const settingsSort = ref<SettingSort>('domain')
  const settingsSortDesc = ref(false)
  const eventFilter = ref<EventFilter>('all')
  const eventWindow = ref<EventWindow>('24h')
  const eventKindFilter = ref<EventKindFilter>('all')
  const eventReadFilter = ref<EventReadFilter>('all')
  const eventQuery = ref('')
  const shutdownSeconds = ref(120)
  const confirmPowerOff = ref(false)

  const connected = computed(() => token.value.trim().length > 0)
  const client = computed(() => new OpenApcApi(token.value, apiBase.value))
  const snapshot = computed<UpsSnapshot | null>(() => snapshotResponse.value?.snapshot ?? null)
  const snapshotLineState = computed<LineState>(() => {
    const explicit = normalizeLineState(snapshot.value?.line_state)
    return explicit === 'unknown' ? lineStateFromRawStatus(snapshot.value?.raw_status) : explicit
  })
  const canWrite = computed(() => config.value?.web.allow_writes ?? false)
  const canPowerOff = computed(() => config.value?.web.allow_power_off ?? false)
  const unreadEventCount = computed(() => events.value.filter(event => !event.read).length)
  const refreshIntervalMs = computed(() => Math.max(5000, (config.value?.agent.poll_interval_secs ?? 5) * 1000))
  let refreshTimer: ReturnType<typeof window.setInterval> | null = null
  let clockTimer: ReturnType<typeof window.setInterval> | null = null
  let lastBrowserResumeRefreshAt = 0

  const metricCards = computed(() => [{
    label: 'Unread',
    value: unreadEventCount.value.toString(),
    detail: 'events',
    icon: 'i-lucide-mail',
    action: null
  }, {
    label: 'Battery',
    value: formatPercent(snapshot.value?.battery_capacity_percent),
    detail: formatVoltage(snapshot.value?.battery_voltage_volts),
    icon: 'i-lucide-battery-medium',
    action: null
  }, {
    label: 'Remaining runtime',
    value: formatDuration(snapshot.value?.runtime_remaining_secs),
    detail: null,
    icon: 'i-lucide-clock-3',
    action: null
  }, {
    label: 'Load',
    value: formatPercent(snapshot.value?.load_percent),
    detail: null,
    icon: 'i-lucide-activity',
    action: null
  }, {
    label: 'Energy',
    value: formatEnergyKwh(snapshot.value?.energy_kwh),
    detail: null,
    icon: 'i-lucide-zap',
    action: {
      tooltip: 'Reset energy counter',
      disabled: !canWrite.value || snapshot.value?.energy_kwh == null,
      onClick: resetEnergyCounter
    }
  }])

  const isLowBattery = computed(() => {
    const value = snapshot.value?.battery_capacity_percent
    return value != null && value <= (config.value?.ups.low_battery_percent ?? 15)
  })

  const isLowRuntime = computed(() => {
    const value = snapshot.value?.runtime_remaining_secs
    return value != null && value <= (config.value?.ups.low_runtime_secs ?? 300)
  })

  const isHighOutputLoad = computed(() => {
    const value = snapshot.value?.load_percent
    return value != null && value > (config.value?.ups.output_load_threshold_percent ?? 100)
  })

  const dashboardStatus = computed(() => {
    const currentSnapshot = snapshot.value
    if (!currentSnapshot) {
      return {
        label: 'No snapshot',
        detail: health.value?.status === 'ok'
          ? 'Agent is reachable; waiting for the next UPS sample.'
          : 'Connect to an OpenAPC agent to load live UPS telemetry.',
        icon: 'i-lucide-radar',
        tone: 'warning' as const
      }
    }

    if (snapshotLineState.value === 'on_battery') {
      return {
        label: 'On battery',
        detail: `${formatDuration(currentSnapshot.runtime_remaining_secs)} remaining at ${formatPercent(currentSnapshot.load_percent)} load.`,
        icon: 'i-lucide-battery-warning',
        tone: isLowBattery.value || isLowRuntime.value || isHighOutputLoad.value ? 'error' as const : 'warning' as const
      }
    }

    if (isLowBattery.value) {
      return {
        label: 'Low battery',
        detail: `${formatPercent(snapshot.value?.battery_capacity_percent)} is at or below the configured threshold.`,
        icon: 'i-lucide-battery-low',
        tone: 'error' as const
      }
    }

    if (isLowRuntime.value) {
      return {
        label: 'Low runtime',
        detail: `${formatDuration(snapshot.value?.runtime_remaining_secs)} is at or below the configured threshold.`,
        icon: 'i-lucide-clock-alert',
        tone: 'error' as const
      }
    }

    if (isHighOutputLoad.value) {
      return {
        label: 'Output load high',
        detail: `${formatPercent(snapshot.value?.load_percent)} is above the configured event threshold.`,
        icon: 'i-lucide-gauge',
        tone: 'error' as const
      }
    }

    if (snapshotLineState.value !== 'online') {
      return {
        label: snapshotLineState.value === 'unknown' ? 'Connection lost' : lineStateLabel(snapshotLineState.value),
        detail: snapshot.value?.raw_status
          ? snapshot.value.raw_status
          : 'The agent cannot read a current UPS sample.',
        icon: snapshotLineState.value === 'unknown' ? 'i-lucide-wifi-off' : 'i-lucide-circle-help',
        tone: lineStateTone(snapshotLineState.value)
      }
    }

    return {
      label: 'Online',
      detail: `${snapshot.value?.model ?? 'UPS'} is reporting stable utility power.`,
      icon: 'i-lucide-circle-check',
      tone: 'success' as const
    }
  })

  const healthTone = computed<UiColor>(() => health.value?.status === 'ok' ? 'success' : 'warning')

  const shutdownStatus = computed(() => snapshotResponse.value?.shutdown_status ?? null)
  const runtimeCalibrationStatus = computed(() => snapshotResponse.value?.runtime_calibration_status ?? null)

  const shutdownRemainingSecs = computed(() => {
    const status = shutdownStatus.value
    if (status?.kind !== 'pending' || status.due_at_secs == null) {
      return null
    }

    return Math.max(0, status.due_at_secs - Math.floor(nowMs.value / 1000))
  })

  const dashboardBanners = computed<DashboardBanner[]>(() => {
    const banners: DashboardBanner[] = []

    if (!connected.value) {
      banners.push({
        key: 'api-disconnected',
        title: 'API disconnected',
        detail: 'No bearer token is configured for this browser session.',
        icon: 'i-lucide-plug-zap',
        tone: 'warning'
      })
    } else if (error.value) {
      banners.push({
        key: 'api-error',
        title: 'Agent connection problem',
        detail: error.value,
        icon: 'i-lucide-wifi-off',
        tone: 'error'
      })
    }

    if (snapshotLineState.value === 'unknown' && snapshot.value) {
      banners.push({
        key: 'ups-communication',
        title: 'UPS communication lost',
        detail: snapshot.value.raw_status ?? 'The agent cannot read a current UPS sample.',
        icon: 'i-lucide-cable',
        tone: 'error'
      })
    } else if (snapshotLineState.value === 'on_battery') {
      banners.push({
        key: 'on-battery',
        title: 'UPS on battery',
        detail: `${formatDuration(snapshot.value?.runtime_remaining_secs)} remaining at ${formatPercent(snapshot.value?.load_percent)} load.`,
        icon: 'i-lucide-battery-warning',
        tone: isLowBattery.value || isLowRuntime.value ? 'error' : 'warning'
      })
    }

    if (snapshotLineState.value !== 'on_battery' && isLowBattery.value) {
      banners.push({
        key: 'low-battery',
        title: 'Low battery',
        detail: `${formatPercent(snapshot.value?.battery_capacity_percent)} is at or below the configured threshold.`,
        icon: 'i-lucide-battery-low',
        tone: 'error'
      })
    }

    if (snapshotLineState.value !== 'on_battery' && isLowRuntime.value) {
      banners.push({
        key: 'low-runtime',
        title: 'Low runtime',
        detail: `${formatDuration(snapshot.value?.runtime_remaining_secs)} is at or below the configured threshold.`,
        icon: 'i-lucide-clock-alert',
        tone: 'error'
      })
    }

    if (isHighOutputLoad.value) {
      banners.push({
        key: 'high-load',
        title: 'Output load high',
        detail: `${formatPercent(snapshot.value?.load_percent)} is above the configured event threshold.`,
        icon: 'i-lucide-gauge',
        tone: 'error'
      })
    }

    if (runtimeCalibrationStatus.value?.kind === 'running') {
      banners.push({
        key: 'runtime-calibration-running',
        title: 'Runtime calibration running',
        detail: 'The UPS may discharge the battery while utility power is online.',
        icon: 'i-lucide-battery-charging',
        tone: 'warning'
      })
    } else if (runtimeCalibrationStatus.value?.kind === 'failed') {
      banners.push({
        key: 'runtime-calibration-failed',
        title: 'Runtime calibration failed',
        detail: runtimeCalibrationStatus.value.status ?? 'The UPS reported a runtime calibration failure.',
        icon: 'i-lucide-circle-alert',
        tone: 'error'
      })
    } else if (runtimeCalibrationStatus.value?.kind === 'aborted') {
      banners.push({
        key: 'runtime-calibration-aborted',
        title: 'Runtime calibration aborted',
        detail: runtimeCalibrationStatus.value.status ?? 'The UPS reported that runtime calibration was aborted.',
        icon: 'i-lucide-ban',
        tone: 'warning'
      })
    }

    if (shutdownStatus.value?.kind === 'pending') {
      banners.push({
        key: 'shutdown-pending',
        title: 'Shutdown scheduled',
        detail: `${formatDuration(shutdownRemainingSecs.value)} remaining before shutdown starts.`,
        icon: 'i-lucide-timer',
        tone: 'error'
      })
    } else if (shutdownStatus.value?.kind === 'started') {
      banners.push({
        key: 'shutdown-started',
        title: 'Shutdown started',
        detail: 'OpenAPC has started the configured shutdown sequence.',
        icon: 'i-lucide-power',
        tone: 'error'
      })
    }

    return banners
  })

  const settingsStats = computed(() => {
    const available = settings.value.filter(setting => setting.available).length
    const writable = settings.value.filter(setting => setting.access !== 'read').length
    const powerControl = settings.value.filter(setting => setting.domain === 'power-control').length
    const commands = settings.value.filter(setting => setting.access === 'command').length
    return {
      total: settings.value.length,
      available,
      writable,
      commands,
      powerControl,
      unavailable: Math.max(0, settings.value.length - available)
    }
  })

  const hasActiveSettingsFilters = computed(() => {
    return settingsQuery.value.trim().length > 0
      || selectedSettingDomain.value !== 'all'
      || settingsFilter.value !== 'all'
  })

  const settingsCoveragePercent = computed(() => {
    if (settingsStats.value.total === 0) {
      return 0
    }
    return Math.round((settingsStats.value.available / settingsStats.value.total) * 100)
  })

  const settingsCapabilityRows = computed(() => [{
    name: 'available',
    label: 'Available settings',
    description: `${settingsCoveragePercent.value}% of known PowerChute points are exposed by this UPS.`,
    value: `${settingsStats.value.available}/${settingsStats.value.total}`,
    color: settingsStats.value.unavailable > 0 ? 'warning' as const : 'success' as const
  }, {
    name: 'writes',
    label: 'Write policy',
    description: `${settingsStats.value.writable} PowerChute points are writable or command fields.`,
    value: canWrite.value ? 'enabled' : 'locked',
    color: canWrite.value ? 'primary' as const : 'neutral' as const
  }, {
    name: 'commands',
    label: 'Command fields',
    description: 'Self-test, calibration, shutdown, and output command paths.',
    value: settingsStats.value.commands.toString(),
    color: settingsStats.value.commands > 0 ? 'warning' as const : 'neutral' as const
  }, {
    name: 'power',
    label: 'Power impact',
    description: `${settingsStats.value.powerControl} settings can affect UPS output or timing.`,
    value: canPowerOff.value ? 'armed' : 'guarded',
    color: canPowerOff.value ? 'warning' as const : 'neutral' as const
  }])

  const settingDomainCards = computed(() => {
    const domains = new Set(settings.value.map(setting => setting.domain))
    const orderedDomains = [
      ...settingDomainOrder.filter(domain => domains.has(domain) || settings.value.length === 0),
      ...[...domains].filter(domain => !settingDomainOrder.includes(domain))
    ]

    return [{
      id: 'all',
      ...domainMeta('all'),
      total: settings.value.length,
      available: settingsStats.value.available,
      writable: settingsStats.value.writable,
      unavailable: settingsStats.value.unavailable
    }, ...orderedDomains.map((domain) => {
      const items = settings.value.filter(setting => setting.domain === domain)
      return {
        id: domain,
        ...domainMeta(domain),
        total: items.length,
        available: items.filter(setting => setting.available).length,
        writable: items.filter(setting => setting.access !== 'read').length,
        unavailable: items.filter(setting => !setting.available).length
      }
    })]
  })

  const visibleSettingDomainCards = computed(() => {
    return settingDomainCards.value.filter(card => card.id !== 'all')
  })

  const generalSettings = computed(() =>
    settings.value.filter(setting => setting.available && setting.general_write)
  )

  const highlightedSettings = computed(() => {
    return highlightedSettingNames
      .map(name => settings.value.find(setting => setting.name === name))
      .filter((setting): setting is SettingResponse => Boolean(setting))
  })

  const powerSettings = computed(() => {
    return settings.value
      .filter(setting => setting.domain === 'power-control' || setting.access !== 'read')
      .slice(0, 6)
  })

  const protectionCards = computed(() => [{
    label: 'Low battery',
    value: config.value ? `${config.value.ups.low_battery_percent}%` : '-',
    current: formatPercent(snapshot.value?.battery_capacity_percent),
    icon: 'i-lucide-battery-low',
    tone: isLowBattery.value ? 'error' as const : 'neutral' as const
  }, {
    label: 'Low runtime',
    value: formatDuration(config.value?.ups.low_runtime_secs),
    current: formatDuration(snapshot.value?.runtime_remaining_secs),
    icon: 'i-lucide-clock-alert',
    tone: isLowRuntime.value ? 'error' as const : 'neutral' as const
  }, {
    label: 'Output load',
    value: config.value ? `${config.value.ups.output_load_threshold_percent}%` : '-',
    current: formatPercent(snapshot.value?.load_percent),
    icon: 'i-lucide-gauge',
    tone: isHighOutputLoad.value ? 'error' as const : 'neutral' as const
  }, {
    label: 'Host shutdown',
    value: config.value?.shutdown.execute ? 'Armed' : 'Dry-run',
    current: formatDuration(config.value?.shutdown.delay_secs),
    icon: 'i-lucide-power',
    tone: config.value?.shutdown.execute ? 'warning' as const : 'neutral' as const
  }, {
    label: 'UPS output',
    value: config.value?.ups.turn_off_on_shutdown ? 'Scheduled' : 'Manual',
    current: formatDuration(config.value?.ups.turn_off_delay_secs),
    icon: 'i-lucide-plug-zap',
    tone: config.value?.ups.turn_off_on_shutdown ? 'warning' as const : 'neutral' as const
  }])

  const lastRefreshLabel = computed(() => {
    if (lastRefreshAt.value == null) {
      return 'Never'
    }
    return new Date(lastRefreshAt.value).toLocaleTimeString()
  })

  const apiBaseLabel = computed(() => apiBase.value || 'same origin')

  const filteredSettings = computed(() => {
    const query = settingsQuery.value.trim().toLowerCase()
    return settings.value.filter((setting) => {
      const matchesQuery = !query || [
        setting.name,
        settingLabel(setting),
        settingDescription(setting),
        setting.target,
        setting.domain,
        domainMeta(setting.domain).label,
        setting.openapc,
        setting.decoded ?? ''
      ].some(value => value.toLowerCase().includes(query))
      const matchesDomain = selectedSettingDomain.value === 'all' || setting.domain === selectedSettingDomain.value
      const matchesFilter = settingsFilter.value === 'all'
        || (settingsFilter.value === 'available' && setting.available)
        || (settingsFilter.value === 'writable' && setting.access !== 'read')
        || (settingsFilter.value === 'command' && setting.access === 'command')
        || (settingsFilter.value === 'unavailable' && !setting.available)
      return matchesQuery && matchesDomain && matchesFilter
    }).sort((left, right) => compareSettings(left, right, settingsSort.value, settingsSortDesc.value))
  })

  const filteredEvents = computed(() => {
    const query = eventQuery.value.trim().toLowerCase()
    return windowedEvents.value.filter((event) => {
      const matchesSeverity = eventFilter.value === 'all'
        || (eventFilter.value === 'attention' && (event.severity === 'error' || event.severity === 'warning'))
        || event.severity === eventFilter.value
      const matchesKind = eventKindMatchesFilter(event, eventKindFilter.value)
      const matchesRead = eventReadFilter.value === 'all'
        || (eventReadFilter.value === 'read' && event.read)
        || (eventReadFilter.value === 'unread' && !event.read)
      const matchesQuery = !query
        || event.kind.toLowerCase().includes(query)
        || event.message.toLowerCase().includes(query)
      return matchesSeverity && matchesKind && matchesRead && matchesQuery
    })
  })

  const eventSinceSecs = computed(() => {
    const now = Math.floor(Date.now() / 1000)
    switch (eventWindow.value) {
      case '1h':
        return now - 3600
      case '6h':
        return now - 6 * 3600
      case '24h':
        return now - 24 * 3600
      case '7d':
        return now - 7 * 24 * 3600
      default:
        return null
    }
  })

  const eventWindowLabel = computed(() => {
    switch (eventWindow.value) {
      case '1h':
        return 'Last hour'
      case '6h':
        return 'Last 6 hours'
      case '24h':
        return 'Last 24 hours'
      case '7d':
        return 'Last 7 days'
      default:
        return 'All retained'
    }
  })

  const windowedEvents = computed(() => {
    if (eventSinceSecs.value == null) {
      return events.value
    }
    return events.value.filter(event => event.timestamp_secs >= eventSinceSecs.value!)
  })

  const eventStats = computed(() => {
    const total = windowedEvents.value.length
    const unread = windowedEvents.value.filter(event => !event.read).length
    const errors = windowedEvents.value.filter(event => event.severity === 'error').length
    const warnings = windowedEvents.value.filter(event => event.severity === 'warning').length
    const last = windowedEvents.value.length > 0 ? windowedEvents.value[windowedEvents.value.length - 1] : null
    return {
      total,
      unread,
      attention: errors + warnings,
      errors,
      last: last ? formatTime(last.timestamp_secs) : '-'
    }
  })

  const displayedEvents = computed(() => [...filteredEvents.value].reverse())
  const notificationEvents = computed(() => {
    return [...events.value]
      .reverse()
      .slice(0, 20)
  })

  onMounted(() => {
    startStatusClock()
    if (connected.value) {
      void refreshAll()
    }
    startAutoRefresh()
    window.addEventListener('focus', refreshAfterBrowserResume)
    window.addEventListener('pageshow', refreshAfterBrowserResume)
    document.addEventListener('visibilitychange', refreshAfterBrowserResume)
  })

  onBeforeUnmount(() => {
    window.removeEventListener('focus', refreshAfterBrowserResume)
    window.removeEventListener('pageshow', refreshAfterBrowserResume)
    document.removeEventListener('visibilitychange', refreshAfterBrowserResume)
    stopStatusClock()
    stopAutoRefresh()
  })

  watch([connected, autoRefresh, refreshIntervalMs], () => {
    sessionStorage.setItem('openapc.autoRefresh', autoRefresh.value ? 'true' : 'false')
    startAutoRefresh()
  })

  async function connect() {
    const nextToken = tokenDraft.value.trim()
    const nextBase = apiBaseDraft.value.trim().replace(/\/$/, '')
    if (!nextToken) {
      error.value = 'Bearer token is required'
      return
    }

    token.value = nextToken
    apiBase.value = nextBase
    sessionStorage.setItem('openapc.token', nextToken)
    sessionStorage.setItem('openapc.apiBase', nextBase)
    await refreshAll()
  }

  function disconnect() {
    token.value = ''
    tokenDraft.value = ''
    sessionStorage.removeItem('openapc.token')
    health.value = null
    snapshotResponse.value = null
    history.value = null
    events.value = []
    config.value = null
    generalConfigSettings.value = []
    settings.value = []
    selectedSetting.value = null
    shutdownTarget.value = null
    lastRefreshAt.value = null
    stopAutoRefresh()
  }

  async function refreshLiveData() {
    loading.value = true
    error.value = ''
    eventsError.value = ''
    targetError.value = ''

    try {
      const [nextHealth, nextSnapshot, nextConfig, nextHistory] = await Promise.all([
        client.value.get<HealthResponse>('/api/v1/health'),
        client.value.get<SnapshotResponse>('/api/v1/ups/snapshot'),
        client.value.get<ConfigResponse>('/api/v1/config'),
        client.value.get<HistoryResponse>('/api/v1/ups/history')
      ])
      health.value = nextHealth
      snapshotResponse.value = nextSnapshot
      config.value = nextConfig
      history.value = nextHistory
      lastRefreshAt.value = Date.now()
      nowMs.value = Date.now()
    } catch (err) {
      error.value = errorMessage(err)
      if (err instanceof ApiError && err.status === 401) {
        disconnect()
      }
    }

    loading.value = false

    if (connected.value) {
      void Promise.all([refreshShutdownTarget(), refreshEvents()])
    }
  }

  async function refreshAll() {
    loading.value = true
    error.value = ''
    eventsError.value = ''
    settingsError.value = ''
    targetError.value = ''

    try {
      const [nextHealth, nextSnapshot, nextConfig, nextGeneralConfig, nextHistory] = await Promise.all([
        client.value.get<HealthResponse>('/api/v1/health'),
        client.value.get<SnapshotResponse>('/api/v1/ups/snapshot'),
        client.value.get<ConfigResponse>('/api/v1/config'),
        client.value.get<GeneralConfigSettingsResponse>('/api/v1/config/general-settings'),
        client.value.get<HistoryResponse>('/api/v1/ups/history')
      ])
      health.value = nextHealth
      snapshotResponse.value = nextSnapshot
      config.value = nextConfig
      generalConfigSettings.value = nextGeneralConfig.settings
      syncGeneralConfigDrafts()
      history.value = nextHistory
      lastRefreshAt.value = Date.now()
      nowMs.value = Date.now()
    } catch (err) {
      error.value = errorMessage(err)
      if (err instanceof ApiError && err.status === 401) {
        disconnect()
      }
    }

    loading.value = false

    if (connected.value) {
      void Promise.all([refreshSettings(), refreshShutdownTarget(), refreshEvents()])
    }
  }

  function startAutoRefresh() {
    stopAutoRefresh()
    if (!connected.value || !autoRefresh.value) {
      return
    }

    refreshTimer = window.setInterval(() => {
      if (!loading.value) {
        void refreshLiveData()
      }
    }, refreshIntervalMs.value)
  }

  function stopAutoRefresh() {
    if (refreshTimer == null) {
      return
    }

    window.clearInterval(refreshTimer)
    refreshTimer = null
  }

  function refreshAfterBrowserResume() {
    if (document.visibilityState === 'hidden') {
      return
    }
    if (!connected.value || !autoRefresh.value || loading.value) {
      return
    }

    const now = Date.now()
    if (now - lastBrowserResumeRefreshAt < 1000) {
      return
    }

    lastBrowserResumeRefreshAt = now
    void refreshLiveData()
  }

  function startStatusClock() {
    stopStatusClock()
    nowMs.value = Date.now()
    clockTimer = window.setInterval(() => {
      nowMs.value = Date.now()
    }, 1000)
  }

  function stopStatusClock() {
    if (clockTimer == null) {
      return
    }

    window.clearInterval(clockTimer)
    clockTimer = null
  }

  async function refreshSettings() {
    try {
      const response = await client.value.get<SettingsListResponse>('/api/v1/powerchute/settings')
      settings.value = response.settings
      syncSettingDrafts()
      if (selectedSetting.value) {
        selectedSetting.value = settings.value.find(item => item.name === selectedSetting.value?.name) ?? null
      }
    } catch (err) {
      settingsError.value = errorMessage(err)
      settings.value = []
    }
  }

  async function refreshGeneralConfigSettings() {
    try {
      const [nextConfig, response] = await Promise.all([
        client.value.get<ConfigResponse>('/api/v1/config'),
        client.value.get<GeneralConfigSettingsResponse>('/api/v1/config/general-settings')
      ])
      config.value = nextConfig
      generalConfigSettings.value = response.settings
      syncGeneralConfigDrafts()
    } catch (err) {
      settingsError.value = errorMessage(err)
      generalConfigSettings.value = []
    }
  }

  async function refreshShutdownTarget() {
    try {
      shutdownTarget.value = await client.value.get<ShutdownTargetResponse>('/api/v1/ups/shutdown-target')
    } catch (err) {
      targetError.value = errorMessage(err)
      shutdownTarget.value = null
    }
  }

  async function refreshEvents() {
    eventsError.value = ''
    try {
      const params = new URLSearchParams({ limit: '500' })
      const response = await client.value.get<EventsResponse>(`/api/v1/events?${params}`)
      events.value = response.events
    } catch (err) {
      eventsError.value = errorMessage(err)
      events.value = []
    }
  }

  function selectSetting(setting: SettingResponse) {
    selectedSetting.value = setting
    ensureSettingDraft(setting)
  }

  function openSettingsDomain(domain: string) {
    selectedSettingDomain.value = domain
    settingsFilter.value = 'all'
  }

  function resetSettingsFilters() {
    settingsQuery.value = ''
    selectedSettingDomain.value = 'all'
    settingsFilter.value = 'all'
  }

  function syncSettingDrafts() {
    const previous = settingDrafts.value
    const next: Record<string, string> = {}
    for (const setting of settings.value) {
      next[setting.name] = previous[setting.name] ?? defaultSettingDraft(setting)
    }
    settingDrafts.value = next
  }

  function syncGeneralConfigDrafts() {
    const previous = generalConfigDrafts.value
    const next: Record<string, string> = {}
    for (const setting of generalConfigSettings.value) {
      next[setting.name] = previous[setting.name] ?? setting.value
    }
    generalConfigDrafts.value = next
  }

  function ensureSettingDraft(setting: SettingResponse) {
    if (settingDrafts.value[setting.name] == null) {
      settingDrafts.value = {
        ...settingDrafts.value,
        [setting.name]: defaultSettingDraft(setting)
      }
    }
  }

  function defaultSettingDraft(setting: SettingResponse): string {
    return setting.value?.toString() ?? setting.decoded ?? ''
  }

  function settingOptions(setting: SettingResponse): AllowedSettingValue[] {
    return parseAllowedValues(setting.allowed_values)
  }

  function settingInputAttrs(setting: SettingResponse): Record<string, number | string> {
    const attrs: Record<string, number | string> = {}
    if (setting.value_kind === 'integer') {
      attrs.type = 'number'
    }
    if (setting.minimum != null) {
      attrs.min = setting.minimum
    }
    if (setting.maximum != null) {
      attrs.max = setting.maximum
    }
    if (setting.step != null) {
      attrs.step = Math.abs(setting.step)
    }
    return attrs
  }

  function generalConfigInputAttrs(setting: GeneralConfigSettingResponse): Record<string, number | string> {
    const attrs: Record<string, number | string> = {}
    if (setting.value_kind === 'integer') {
      attrs.type = 'number'
    }
    if (setting.minimum != null) {
      attrs.min = setting.minimum
    }
    if (setting.maximum != null) {
      attrs.max = setting.maximum
    }
    if (setting.step != null) {
      attrs.step = Math.abs(setting.step)
    }
    return attrs
  }

  function settingRangeLabel(setting: SettingResponse): string {
    if (setting.value_kind !== 'integer') {
      return ''
    }
    if (setting.minimum == null || setting.maximum == null) {
      return ''
    }

    const step = setting.step == null ? '' : `, step ${Math.abs(setting.step)}`
    const unit = setting.unit ?? ''
    return `${setting.minimum}${unit}-${setting.maximum}${unit}${step}`
  }

  function canWriteSetting(setting: SettingResponse): boolean {
    return canWrite.value && setting.available && setting.general_write
  }

  function canWriteGeneralConfig(setting: GeneralConfigSettingResponse): boolean {
    return canWrite.value && setting.writable
  }

  function settingOpenApcItems(setting: SettingResponse): string[] {
    return setting.openapc.split(',').map(item => item.trim()).filter(Boolean)
  }

  async function writeSetting(setting: SettingResponse) {
    actionResult.value = ''
    loading.value = true
    try {
      const value = settingDrafts.value[setting.name] ?? defaultSettingDraft(setting)
      const response = await client.value.put<SettingWriteResponse>(
        `/api/v1/powerchute/settings/${encodeURIComponent(setting.name)}`,
        { value: String(value) }
      )
      actionResult.value = `${response.name} set to ${response.decoded}`
      settingDrafts.value[response.name] = response.current.toString()
      await refreshSettings()
    } catch (err) {
      error.value = errorMessage(err)
    }
    loading.value = false
  }

  async function writeGeneralConfigSetting(setting: GeneralConfigSettingResponse) {
    actionResult.value = ''
    error.value = ''
    loading.value = true
    try {
      const value = generalConfigDrafts.value[setting.name] ?? setting.value
      const response = await client.value.put<GeneralConfigWriteResponse>(
        `/api/v1/config/general-settings/${encodeURIComponent(setting.name)}`,
        { value: String(value) }
      )
      actionResult.value = `${setting.label} set to ${response.decoded}`
      generalConfigDrafts.value[response.name] = response.value
      await refreshGeneralConfigSettings()
    } catch (err) {
      error.value = errorMessage(err)
    }
    loading.value = false
  }

  async function runTestCommand(kind: 'self-test' | 'runtime-calibration' | 'abort-runtime-calibration') {
    actionResult.value = ''
    error.value = ''
    loading.value = true
    try {
      const response = kind === 'self-test'
        ? await client.value.post<TestCommandResponse>('/api/v1/ups/self-tests')
        : kind === 'runtime-calibration'
          ? await client.value.post<TestCommandResponse>('/api/v1/ups/runtime-calibrations')
          : await client.value.delete<TestCommandResponse>('/api/v1/ups/runtime-calibrations/current')
      actionResult.value = `${response.command}: ${response.status}`
    } catch (err) {
      error.value = errorMessage(err)
    }
    loading.value = false
  }

  async function scheduleOutputShutdown() {
    actionResult.value = ''
    error.value = ''
    loading.value = true
    try {
      const response = await client.value.post<OutputShutdownResponse>('/api/v1/ups/output-shutdowns', {
        seconds: Number(shutdownSeconds.value)
      })
      actionResult.value = `UPS output shutdown scheduled at ${response.delay_secs}s`
      confirmPowerOff.value = false
      await refreshShutdownTarget()
    } catch (err) {
      error.value = errorMessage(err)
    }
    loading.value = false
  }

  async function resetEnergyCounter() {
    actionResult.value = ''
    error.value = ''
    loading.value = true
    try {
      await client.value.post<EnergyResetResponse>('/api/v1/ups/energy-resets')
      actionResult.value = 'Energy counter reset'
      await refreshAll()
    } catch (err) {
      error.value = errorMessage(err)
    }
    loading.value = false
  }

  function eventId(event: EventResponse): string {
    return event.id
  }

  function isEventRead(event: EventResponse): boolean {
    return event.read
  }

  async function markEventRead(event: EventResponse, read = true) {
    eventsError.value = ''
    try {
      await client.value.put<EventActionResponse>(
        `/api/v1/events/${encodeURIComponent(eventId(event))}`,
        { read }
      )
      events.value = events.value.map(item => item.id === event.id ? { ...item, read } : item)
    } catch (err) {
      eventsError.value = errorMessage(err)
    }
  }

  async function markAllEventsRead() {
    eventsError.value = ''
    try {
      await client.value.post<EventActionResponse>('/api/v1/events/read')
      events.value = events.value.map(event => ({ ...event, read: true }))
    } catch (err) {
      eventsError.value = errorMessage(err)
    }
  }

  async function deleteEvent(event: EventResponse) {
    eventsError.value = ''
    try {
      await client.value.delete<EventActionResponse>(`/api/v1/events/${encodeURIComponent(eventId(event))}`)
      events.value = events.value.filter(item => item.id !== event.id)
    } catch (err) {
      eventsError.value = errorMessage(err)
    }
  }

  async function deleteAllEvents() {
    eventsError.value = ''
    try {
      await client.value.delete<EventActionResponse>('/api/v1/events')
      events.value = []
    } catch (err) {
      eventsError.value = errorMessage(err)
    }
  }

  return {
    tokenDraft,
    apiBaseDraft,
    loading,
    error,
    eventsError,
    settingsError,
    targetError,
    actionResult,
    autoRefresh,
    health,
    snapshotResponse,
    config,
    generalConfigSettings,
    settings,
    generalConfigDrafts,
    settingDrafts,
    selectedSetting,
    shutdownTarget,
    history,
    events,
    settingsQuery,
    settingsFilter,
    selectedSettingDomain,
    settingsSort,
    settingsSortDesc,
    eventFilter,
    eventWindow,
    eventKindFilter,
    eventReadFilter,
    eventQuery,
    shutdownSeconds,
    confirmPowerOff,
    connected,
    snapshot,
    snapshotLineState,
    canWrite,
    canPowerOff,
    unreadEventCount,
    metricCards,
    dashboardStatus,
    dashboardBanners,
    healthTone,
    settingsStats,
    hasActiveSettingsFilters,
    settingsCapabilityRows,
    visibleSettingDomainCards,
    generalSettings,
    highlightedSettings,
    powerSettings,
    protectionCards,
    lastRefreshLabel,
    apiBaseLabel,
    filteredSettings,
    displayedEvents,
    notificationEvents,
    eventWindowLabel,
    eventStats,
    connect,
    disconnect,
    refreshAll,
    refreshGeneralConfigSettings,
    refreshSettings,
    refreshShutdownTarget,
    refreshEvents,
    selectSetting,
    openSettingsDomain,
    resetSettingsFilters,
    settingOptions,
    settingInputAttrs,
    generalConfigInputAttrs,
    settingRangeLabel,
    canWriteGeneralConfig,
    canWriteSetting,
    settingOpenApcItems,
    writeGeneralConfigSetting,
    writeSetting,
    runTestCommand,
    scheduleOutputShutdown,
    resetEnergyCounter,
    eventId,
    isEventRead,
    markEventRead,
    markAllEventsRead,
    deleteEvent,
    deleteAllEvents,
    domainMeta,
    settingLabel,
    settingDescription,
    settingValue,
    settingAccessLabel,
    settingRiskLabel,
    settingAccessColor,
    settingRiskColor,
    settingAvailabilityColor,
    formatOpenApcCapability,
    lineStateLabel,
    eventKindLabel,
    eventIcon,
    eventBorderClass,
    formatPercent,
    formatDuration,
    formatTime
  }
}

export const useOpenApc = createSharedComposable(_useOpenApc)

function errorMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

function domainMeta(domain: string): SettingDomainMeta {
  if (domain === 'all') {
    return {
      label: 'All settings',
      icon: 'i-lucide-layout-list',
      description: 'Complete PowerChute HID capability model.'
    }
  }

  return settingDomainMeta[domain] ?? {
    label: humanizeSettingName(domain),
    icon: 'i-lucide-box',
    description: 'PowerChute HID points grouped by reported domain.'
  }
}

function settingLabel(setting: SettingResponse): string {
  return settingNameMeta[setting.name]?.label ?? humanizeSettingName(setting.name)
}

function settingDescription(setting: SettingResponse): string {
  return settingNameMeta[setting.name]?.description ?? domainMeta(setting.domain).description
}

function settingValue(setting: SettingResponse): string {
  if (!setting.available) {
    return 'Unavailable'
  }
  if (setting.decoded != null) {
    return setting.decoded
  }
  if (setting.value != null) {
    return setting.unit ? `${setting.value}${setting.unit}` : setting.value.toString()
  }
  return '-'
}

function settingAccessLabel(setting: SettingResponse): string {
  switch (setting.access) {
    case 'command':
      return 'Command'
    case 'read-write':
      return 'Writable'
    default:
      return 'Read only'
  }
}

function settingRiskLabel(setting: SettingResponse): string {
  switch (setting.risk) {
    case 'power':
      return 'Power impact'
    case 'test':
      return 'Diagnostic'
    case 'config':
      return 'Configuration'
    default:
      return 'Read only'
  }
}

function settingAccessColor(setting: SettingResponse): UiColor {
  if (setting.access === 'command') {
    return 'warning'
  }
  if (setting.access === 'read-write') {
    return 'primary'
  }
  return 'neutral'
}

function settingRiskColor(setting: SettingResponse): UiColor {
  if (setting.risk === 'power') {
    return 'warning'
  }
  if (setting.risk === 'test') {
    return 'primary'
  }
  if (setting.risk === 'config') {
    return 'secondary'
  }
  return 'neutral'
}

function settingAvailabilityColor(setting: SettingResponse): UiColor {
  return setting.available ? 'success' : 'neutral'
}

function compareSettings(
  left: SettingResponse,
  right: SettingResponse,
  sort: SettingSort,
  descending: boolean
): number {
  const direction = descending ? -1 : 1
  let result = 0

  switch (sort) {
    case 'domain':
      result = domainMeta(left.domain).label.localeCompare(domainMeta(right.domain).label)
        || settingLabel(left).localeCompare(settingLabel(right))
      break
    case 'access':
      result = left.access.localeCompare(right.access)
        || settingLabel(left).localeCompare(settingLabel(right))
      break
    case 'value':
      result = settingValue(left).localeCompare(settingValue(right))
        || settingLabel(left).localeCompare(settingLabel(right))
      break
    default:
      result = settingLabel(left).localeCompare(settingLabel(right))
  }

  return result * direction
}

function parseAllowedValues(value: string | null): AllowedSettingValue[] {
  if (!value) {
    return []
  }

  return value.split(',').map((item) => {
    const [raw, ...labelParts] = item.split(':')
    const optionValue = raw.trim()
    const label = labelParts.join(':').trim()
    return {
      value: optionValue,
      label: label ? `${optionValue} - ${label}` : optionValue
    }
  }).filter(item => item.value.length > 0)
}

function formatOpenApcCapability(value: string): string {
  return humanizeSettingName(value)
}

function humanizeSettingName(value: string): string {
  return value
    .replace(/^APCGENERAL_/, '')
    .replace(/^APC_/, '')
    .replace(/_/g, ' ')
    .replace(/-/g, ' ')
    .toLowerCase()
    .replace(/\b\w/g, match => match.toUpperCase())
}

function normalizeLineState(value: string | undefined): LineState {
  switch (value?.trim().toLowerCase().replace('-', '_')) {
    case 'online':
    case 'line':
    case 'utility':
      return 'online'
    case 'on_battery':
    case 'battery':
    case 'battery_power':
      return 'on_battery'
    default:
      return 'unknown'
  }
}

function lineStateFromRawStatus(value: string | null | undefined): LineState {
  const status = value?.toLowerCase() ?? ''
  if (/\bdischarging=1\b/.test(status) || /\bac_present=0\b/.test(status)) {
    return 'on_battery'
  }
  if (/\bac_present=1\b/.test(status) || /\bdischarging=0\b/.test(status)) {
    return 'online'
  }
  return 'unknown'
}

function lineStateLabel(value: UpsSnapshot['line_state'] | undefined): string {
  switch (normalizeLineState(value)) {
    case 'online':
      return 'Online'
    case 'on_battery':
      return 'On battery'
    case 'unknown':
      return 'Unknown'
    default:
      return '-'
  }
}

function lineStateTone(value: UpsSnapshot['line_state'] | undefined): UiColor {
  const state = normalizeLineState(value)
  if (state === 'online') {
    return 'success'
  }
  if (state === 'on_battery') {
    return 'warning'
  }
  return 'error'
}

function eventKindLabel(value: string): string {
  return value
    .split('_')
    .map(part => part.charAt(0).toUpperCase() + part.slice(1))
    .join(' ')
}

function eventIcon(event: EventResponse): string {
  switch (event.kind) {
    case 'online':
      return 'i-lucide-plug'
    case 'on_battery':
      return 'i-lucide-battery-warning'
    case 'low_battery':
      return 'i-lucide-battery-low'
    case 'runtime_low':
      return 'i-lucide-clock-alert'
    case 'output_load_high':
      return 'i-lucide-gauge'
    case 'communication_lost':
      return 'i-lucide-wifi-off'
    case 'shutdown_scheduled':
      return 'i-lucide-calendar-clock'
    case 'shutdown_started':
      return 'i-lucide-power'
    case 'runtime_calibration_started':
      return 'i-lucide-battery-charging'
    case 'runtime_calibration_finished':
      return 'i-lucide-circle-check'
    case 'runtime_calibration_aborted':
      return 'i-lucide-ban'
    case 'runtime_calibration_failed':
      return 'i-lucide-circle-alert'
    default:
      return 'i-lucide-info'
  }
}

function eventKindMatchesFilter(event: EventResponse, filter: EventKindFilter): boolean {
  switch (filter) {
    case 'power':
      return event.kind === 'online' || event.kind === 'on_battery'
    case 'battery':
      return event.kind === 'low_battery'
    case 'runtime':
      return event.kind === 'runtime_low' || event.kind.startsWith('runtime_calibration_')
    case 'load':
      return event.kind === 'output_load_high'
    case 'shutdown':
      return event.kind === 'shutdown_scheduled' || event.kind === 'shutdown_started'
    case 'communication':
      return event.kind === 'communication_lost'
    case 'info':
      return event.kind === 'info'
    default:
      return true
  }
}

function eventBorderClass(event: EventResponse): string {
  switch (event.severity) {
    case 'error':
      return 'border-error bg-error/5'
    case 'warning':
      return 'border-warning bg-warning/5'
    case 'success':
      return 'border-success bg-success/5'
    default:
      return 'border-transparent hover:border-primary hover:bg-primary/5'
  }
}

function formatPercent(value: number | null | undefined): string {
  return value == null ? '-' : `${value}%`
}

function formatVoltage(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) {
    return '-'
  }
  const formatted = value.toLocaleString(undefined, {
    maximumFractionDigits: value < 100 ? 1 : 0
  })
  return `${formatted} V`
}

function formatEnergyKwh(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) {
    return '-'
  }
  return `${value.toLocaleString(undefined, {
    minimumFractionDigits: value < 10 ? 2 : 1,
    maximumFractionDigits: value < 10 ? 2 : 1
  })} kWh`
}

function formatDuration(value: number | null | undefined): string {
  if (value == null) {
    return '-'
  }
  const hours = Math.floor(value / 3600)
  const minutes = Math.floor((value % 3600) / 60)
  if (hours > 0) {
    return `${hours}h ${minutes}m`
  }
  return `${minutes}m ${value % 60}s`
}

function formatTime(value: number | null | undefined): string {
  return value == null ? '-' : new Date(value * 1000).toLocaleString()
}
