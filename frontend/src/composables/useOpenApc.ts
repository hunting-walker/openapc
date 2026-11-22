import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { createSharedComposable } from '@vueuse/core'

import { ApiError } from '../api'
import {
  errorMessage,
  eventBorderClass,
  eventIcon,
  eventKindLabel,
  formatDuration,
  formatEnergyKwh,
  formatPercent,
  formatTime,
  formatVoltage,
  lineStateFromRawStatus,
  lineStateLabel,
  lineStateTone,
  normalizeLineState
} from '../utils/openapc'
import { useOpenApcEvents } from './useOpenApcEvents'
import { useOpenApcControls } from './useOpenApcControls'
import { useOpenApcConnection } from './useOpenApcConnection'
import { useOpenApcNotifications } from './useOpenApcNotifications'
import { useOpenApcSettings } from './useOpenApcSettings'
import type { UiColor } from './useOpenApcSettings'
export type { EventFilter, EventReadFilter, EventWindow } from './useOpenApcEvents'
export type {
  AllowedSettingValue,
  SettingFilter,
  SettingSort,
  UiColor
} from './useOpenApcSettings'
import type {
  AuthSessionResponse,
  ConfigResponse,
  GeneralConfigSettingsResponse,
  HealthResponse,
  HistoryResponse,
  ShutdownTargetResponse,
  SnapshotResponse,
  UpsSnapshot,
  LineState
} from '../types/openapc'

interface DashboardBanner {
  key: string
  title: string
  detail: string
  icon: string
  tone: UiColor
}

const _useOpenApc = () => {
  const loading = ref(false)
  const error = ref('')
  const targetError = ref('')
  const actionResult = ref('')
  const lastRefreshAt = ref<number | null>(null)
  const nowMs = ref(Date.now())

  const health = ref<HealthResponse | null>(null)
  const snapshotResponse = ref<SnapshotResponse | null>(null)
  const config = ref<ConfigResponse | null>(null)
  const shutdownTarget = ref<ShutdownTargetResponse | null>(null)
  const history = ref<HistoryResponse | null>(null)

  const {
    tokenDraft,
    rememberKey,
    apiBase,
    apiBaseDraft,
    autoRefresh,
    connected,
    client,
    connect,
    disconnect
  } = useOpenApcConnection({
    loading,
    pollIntervalSecs: computed(() => config.value?.agent.poll_interval_secs ?? 5),
    refreshAll: () => refreshAll(),
    refreshLiveData: () => refreshLiveData(),
    clearData: () => clearConnectionData(),
    setError: message => error.value = message
  })
  const snapshot = computed<UpsSnapshot | null>(() => snapshotResponse.value?.snapshot ?? null)
  const authSession = ref<AuthSessionResponse | null>(null)
  const snapshotLineState = computed<LineState>(() => {
    const explicit = normalizeLineState(snapshot.value?.line_state)
    return explicit === 'unknown' ? lineStateFromRawStatus(snapshot.value?.raw_status) : explicit
  })
  const canWrite = computed(() => authSession.value?.can_write ?? false)
  const canPowerOff = computed(() => authSession.value?.can_power_off ?? false)
  const {
    notifyConfig,
    notifyError,
    notifyDefaultsDraft,
    notifyChannels,
    clearNotifyConfig,
    refreshNotifyConfig,
    saveNotifySettings,
    createNotifyChannel,
    updateNotifyChannel,
    toggleNotifyChannel,
    deleteNotifyChannel,
    sendTestNotification
  } = useOpenApcNotifications({
    client,
    canWrite,
    loading,
    error,
    actionResult,
    refreshConfigSummary: async () => {
      config.value = await client.value.get<ConfigResponse>('/api/v1/config')
    }
  })
  const {
    events,
    eventsError,
    eventFilter,
    eventWindow,
    eventKindFilter,
    eventReadFilter,
    eventQuery,
    unreadEventCount,
    eventWindowLabel,
    eventStats,
    displayedEvents,
    notificationEvents,
    refreshEvents,
    eventId,
    isEventRead,
    markEventRead,
    markAllEventsRead,
    deleteEvent,
    deleteAllEvents
  } = useOpenApcEvents(client, canWrite)
  const {
    shutdownSeconds,
    confirmPowerOff,
    runTestCommand,
    scheduleOutputShutdown,
    resetEnergyCounter
  } = useOpenApcControls({
    client,
    canWrite,
    canPowerOff,
    loading,
    error,
    actionResult,
    refreshAll: () => refreshAll(),
    refreshShutdownTarget: () => refreshShutdownTarget()
  })
  let clockTimer: number | null = null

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

  const {
    settingsError,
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
  } = useOpenApcSettings({
    client,
    canWrite,
    canPowerOff,
    loading,
    error,
    actionResult,
    config,
    snapshot,
    isLowBattery,
    isLowRuntime,
    isHighOutputLoad
  })

  const dashboardStatus = computed(() => {
    const currentSnapshot = snapshot.value
    if (!currentSnapshot) {
      return {
        label: 'No snapshot',
        detail: health.value != null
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

  const healthTone = computed<UiColor>(() => {
    if (health.value?.status === 'healthy') {
      return 'success'
    }
    if (health.value?.status === 'degraded') {
      return 'error'
    }
    return 'warning'
  })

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

    if (health.value?.status === 'stale') {
      banners.push({
        key: 'telemetry-stale',
        title: 'UPS telemetry is stale',
        detail: `No new agent snapshot has arrived for ${formatDuration(health.value.snapshot_age_secs)}.`,
        icon: 'i-lucide-clock-alert',
        tone: 'warning'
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

  const lastRefreshLabel = computed(() => {
    if (lastRefreshAt.value == null) {
      return 'Never'
    }
    return new Date(lastRefreshAt.value).toLocaleTimeString()
  })

  const apiBaseLabel = computed(() => apiBase.value || 'same origin')

  onMounted(() => {
    startStatusClock()
  })

  onBeforeUnmount(() => {
    stopStatusClock()
  })

  function clearConnectionData() {
    health.value = null
    snapshotResponse.value = null
    history.value = null
    events.value = []
    config.value = null
    authSession.value = null
    clearNotifyConfig()
    clearSettings()
    shutdownTarget.value = null
    lastRefreshAt.value = null
  }

  async function refreshLiveData() {
    loading.value = true
    error.value = ''
    eventsError.value = ''
    targetError.value = ''

    try {
      if (!authSession.value) {
        await refreshAuthSession()
      }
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
      await refreshAuthSession()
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
      replaceGeneralConfigSettings(nextGeneralConfig.settings)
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
      void Promise.all([
        refreshSettings(),
        refreshNotifyConfig(),
        refreshShutdownTarget(),
        refreshEvents()
      ])
    }
  }

  async function refreshAuthSession() {
    authSession.value = await client.value.get<AuthSessionResponse>('/api/v1/auth/session')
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

  async function refreshShutdownTarget() {
    try {
      shutdownTarget.value = await client.value.get<ShutdownTargetResponse>('/api/v1/ups/shutdown-target')
    } catch (err) {
      targetError.value = errorMessage(err)
      shutdownTarget.value = null
    }
  }

  return {
    tokenDraft,
    rememberKey,
    apiBaseDraft,
    loading,
    error,
    eventsError,
    settingsError,
    targetError,
    actionResult,
    autoRefresh,
    health,
    authSession,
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
    notifyConfig,
    notifyError,
    notifyDefaultsDraft,
    notifyChannels,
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
    refreshNotifyConfig,
    saveNotifySettings,
    createNotifyChannel,
    updateNotifyChannel,
    toggleNotifyChannel,
    deleteNotifyChannel,
    sendTestNotification,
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
