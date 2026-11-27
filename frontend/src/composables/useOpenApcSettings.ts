import { computed, ref } from 'vue'
import type { ComputedRef, Ref } from 'vue'

import { ApiError } from '../api'
import type { OpenApcApi } from '../api'
import type {
  ConfigResponse,
  GeneralConfigSettingResponse,
  GeneralConfigSettingsResponse,
  GeneralConfigWriteResponse,
  SettingResponse,
  SettingsListResponse,
  SettingWriteResponse,
  UpsSnapshot
} from '../types/openapc'
import { errorMessage, formatDuration, formatPercent } from '../utils/openapc'

export type SettingFilter = 'all' | 'available' | 'writable' | 'command' | 'unavailable'
export type SettingSort = 'name' | 'domain' | 'access' | 'value'
export type UiColor = 'primary' | 'secondary' | 'success' | 'info' | 'warning' | 'error' | 'neutral'

interface SettingDomainMeta {
  label: string
  icon: string
  description: string
}

interface SettingNameMeta {
  label: string
  description: string
}

export interface AllowedSettingValue {
  value: string
  label: string
}

interface OpenApcSettingsContext {
  client: ComputedRef<OpenApcApi>
  canWrite: ComputedRef<boolean>
  canPowerOff: ComputedRef<boolean>
  withPendingAction: <T>(key: string, fn: () => Promise<T>) => Promise<T>
  error: Ref<string>
  actionResult: Ref<string>
  config: Ref<ConfigResponse | null>
  snapshot: ComputedRef<UpsSnapshot | null>
  isLowBattery: ComputedRef<boolean>
  isLowRuntime: ComputedRef<boolean>
  isHighOutputLoad: ComputedRef<boolean>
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
  'AUDIBLE_ALARM_CONTROL',
  'APC_TEST_SCHEDULE'
]

export function useOpenApcSettings(context: OpenApcSettingsContext) {
  const {
    client,
    canWrite,
    canPowerOff,
    withPendingAction,
    error,
    actionResult,
    config,
    snapshot,
    isLowBattery,
    isLowRuntime,
    isHighOutputLoad
  } = context
  const settingsError = ref('')
  const powerChuteUnavailableReason = ref('')
  const settingsRefreshing = ref(false)
  const generalConfigLoaded = ref(false)
  const settingsLoaded = ref(false)
  let generalConfigInFlight: Promise<void> | null = null
  let settingsInFlight: Promise<void> | null = null
  const generalConfigSettings = ref<GeneralConfigSettingResponse[]>([])
  const settings = ref<SettingResponse[]>([])
  const generalConfigBaselines = ref<Record<string, string>>({})
  const settingBaselines = ref<Record<string, string>>({})
  const generalConfigDrafts = ref<Record<string, string>>({})
  const settingDrafts = ref<Record<string, string>>({})
  const selectedSetting = ref<SettingResponse | null>(null)
  const settingsQuery = ref('')
  const settingsFilter = ref<SettingFilter>('all')
  const selectedSettingDomain = ref('all')
  const settingsSort = ref<SettingSort>('domain')
  const settingsSortDesc = ref(false)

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

  async function refreshSettings(options?: { force?: boolean }) {
    const requestClient = client.value
    try {
      const response = await requestClient.get<SettingsListResponse>('/api/v1/powerchute/settings')
      if (client.value !== requestClient) {
        return
      }
      settings.value = response.settings
      syncSettingDrafts(options)
      if (selectedSetting.value) {
        selectedSetting.value = settings.value.find(item => item.name === selectedSetting.value?.name) ?? null
      }
      powerChuteUnavailableReason.value = ''
      settingsError.value = ''
      settingsLoaded.value = true
    } catch (err) {
      if (client.value !== requestClient) {
        return
      }
      if (err instanceof ApiError && err.status === 404) {
        settings.value = []
        settingBaselines.value = {}
        settingDrafts.value = {}
        selectedSetting.value = null
        settingsError.value = ''
        powerChuteUnavailableReason.value = err.message
        settingsLoaded.value = true
      } else {
        powerChuteUnavailableReason.value = ''
        settingsError.value = errorMessage(err)
      }
    }
  }

  async function refreshGeneralConfigSettings(options?: { force?: boolean }) {
    const requestClient = client.value
    try {
      const [nextConfig, response] = await Promise.all([
        requestClient.get<ConfigResponse>('/api/v1/config'),
        requestClient.get<GeneralConfigSettingsResponse>('/api/v1/config/general-settings')
      ])
      if (client.value !== requestClient) {
        return
      }
      config.value = nextConfig
      generalConfigSettings.value = response.settings
      syncGeneralConfigDrafts(options)
      settingsError.value = ''
      generalConfigLoaded.value = true
    } catch (err) {
      if (client.value !== requestClient) {
        return
      }
      settingsError.value = errorMessage(err)
    }
  }

  async function ensureSettings() {
    if (settingsLoaded.value) {
      return
    }
    if (settingsInFlight) {
      return settingsInFlight
    }
    const request = refreshSettings().finally(() => {
      if (settingsInFlight === request) {
        settingsInFlight = null
      }
    })
    settingsInFlight = request
    return request
  }

  async function ensureGeneralConfigSettings() {
    if (generalConfigLoaded.value) {
      return
    }
    if (generalConfigInFlight) {
      return generalConfigInFlight
    }
    const request = refreshGeneralConfigSettings().finally(() => {
      if (generalConfigInFlight === request) {
        generalConfigInFlight = null
      }
    })
    generalConfigInFlight = request
    return request
  }

  async function refreshAllSettings(options?: { manual?: boolean, force?: boolean }) {
    if (options?.manual) {
      settingsRefreshing.value = true
    }
    try {
      await Promise.all([
        refreshGeneralConfigSettings({ force: options?.force }),
        refreshSettings({ force: options?.force })
      ])
    } finally {
      if (options?.manual) {
        settingsRefreshing.value = false
      }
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

  function syncSettingDrafts(options?: { force?: boolean }) {
    const force = options?.force === true
    const previousDrafts = settingDrafts.value
    const previousBaselines = settingBaselines.value
    const nextDrafts: Record<string, string> = {}
    const nextBaselines: Record<string, string> = {}
    for (const setting of settings.value) {
      const serverValue = defaultSettingDraft(setting)
      nextBaselines[setting.name] = serverValue
      const prevDraft = previousDrafts[setting.name]
      const prevBaseline = previousBaselines[setting.name]
      if (force || prevDraft == null || prevDraft === prevBaseline) {
        nextDrafts[setting.name] = serverValue
      } else {
        nextDrafts[setting.name] = prevDraft
      }
    }
    settingBaselines.value = nextBaselines
    settingDrafts.value = nextDrafts
  }

  function syncGeneralConfigDrafts(options?: { force?: boolean }) {
    const force = options?.force === true
    const previousDrafts = generalConfigDrafts.value
    const previousBaselines = generalConfigBaselines.value
    const nextDrafts: Record<string, string> = {}
    const nextBaselines: Record<string, string> = {}
    for (const setting of generalConfigSettings.value) {
      const serverValue = setting.value
      nextBaselines[setting.name] = serverValue
      const prevDraft = previousDrafts[setting.name]
      const prevBaseline = previousBaselines[setting.name]
      if (force || prevDraft == null || prevDraft === prevBaseline) {
        nextDrafts[setting.name] = serverValue
      } else {
        nextDrafts[setting.name] = prevDraft
      }
    }
    generalConfigBaselines.value = nextBaselines
    generalConfigDrafts.value = nextDrafts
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
    await withPendingAction(`setting:${setting.name}`, async () => {
      const requestClient = client.value
      actionResult.value = ''
      error.value = ''
      try {
        const value = settingDrafts.value[setting.name] ?? defaultSettingDraft(setting)
        const response = await requestClient.put<SettingWriteResponse>(
          `/api/v1/powerchute/settings/${encodeURIComponent(setting.name)}`,
          { value: String(value) }
        )
        if (client.value !== requestClient) {
          return
        }
        actionResult.value = `${response.name} set to ${response.decoded}`
        const currentValue = response.current.toString()
        settingBaselines.value = {
          ...settingBaselines.value,
          [response.name]: currentValue
        }
        settingDrafts.value[response.name] = currentValue
        await refreshSettings()
      } catch (err) {
        if (client.value !== requestClient) {
          return
        }
        error.value = errorMessage(err)
      }
    })
  }

  async function writeGeneralConfigSetting(setting: GeneralConfigSettingResponse) {
    await withPendingAction(`general:${setting.name}`, async () => {
      const requestClient = client.value
      actionResult.value = ''
      error.value = ''
      try {
        const value = generalConfigDrafts.value[setting.name] ?? setting.value
        const response = await requestClient.put<GeneralConfigWriteResponse>(
          `/api/v1/config/general-settings/${encodeURIComponent(setting.name)}`,
          { value: String(value) }
        )
        if (client.value !== requestClient) {
          return
        }
        actionResult.value = `${setting.label} set to ${response.decoded}`
        generalConfigBaselines.value = {
          ...generalConfigBaselines.value,
          [response.name]: response.value
        }
        generalConfigDrafts.value[response.name] = response.value
        await refreshGeneralConfigSettings()
      } catch (err) {
        if (client.value !== requestClient) {
          return
        }
        error.value = errorMessage(err)
      }
    })
  }

  function replaceGeneralConfigSettings(
    nextSettings: GeneralConfigSettingResponse[],
    options?: { force?: boolean }
  ) {
    generalConfigSettings.value = nextSettings
    syncGeneralConfigDrafts(options)
    generalConfigLoaded.value = true
  }

  function clearSettings() {
    generalConfigLoaded.value = false
    settingsLoaded.value = false
    generalConfigInFlight = null
    settingsInFlight = null
    generalConfigSettings.value = []
    settings.value = []
    generalConfigBaselines.value = {}
    settingBaselines.value = {}
    generalConfigDrafts.value = {}
    settingDrafts.value = {}
    selectedSetting.value = null
    powerChuteUnavailableReason.value = ''
  }

  return {
    settingsError,
    powerChuteUnavailableReason,
    settingsRefreshing,
    generalConfigLoaded,
    settingsLoaded,
    generalConfigSettings,
    settings,
    generalConfigDrafts,
    settingDrafts,
    selectedSetting,
    settingsQuery,
    settingsFilter,
    selectedSettingDomain,
    settingsSort,
    settingsSortDesc,
    settingsStats,
    hasActiveSettingsFilters,
    settingsCapabilityRows,
    visibleSettingDomainCards,
    generalSettings,
    highlightedSettings,
    powerSettings,
    protectionCards,
    filteredSettings,
    replaceGeneralConfigSettings,
    clearSettings,
    refreshGeneralConfigSettings,
    refreshSettings,
    ensureGeneralConfigSettings,
    ensureSettings,
    refreshAllSettings,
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
    domainMeta,
    settingLabel,
    settingDescription,
    settingValue,
    settingAccessLabel,
    settingRiskLabel,
    settingAccessColor,
    settingRiskColor,
    settingAvailabilityColor,
    formatOpenApcCapability
  }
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
