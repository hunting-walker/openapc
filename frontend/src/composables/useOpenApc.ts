import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { createSharedComposable } from '@vueuse/core'

import { ApiError } from '../api'
import type { OpenApcApi } from '../api'
import { isHistorySortedAscending, lowerBoundByTimestamp } from '../utils/chart'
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
  HealthResponse,
  HistoryPoint,
  HistoryResponse,
  ShutdownTargetResponse,
  SnapshotResponse,
  StreamConfigPayload,
  StreamHealthPayload,
  StreamSnapshotPayload,
  UpsSnapshot,
  LineState
} from '../types/openapc'

const MAX_HISTORY_POINTS = 100_000

function isStrictlyIncreasing(points: readonly HistoryPoint[]): boolean {
  for (let i = 1; i < points.length; i += 1) {
    if (points[i]!.timestamp_secs <= points[i - 1]!.timestamp_secs) {
      return false
    }
  }
  return true
}

export function normalizeHistoryPoints(
  points: HistoryPoint[],
  retentionHours: number
): HistoryPoint[] {
  if (points.length === 0) {
    return points
  }

  const sorted = isHistorySortedAscending(points)
    ? points
    : [...points].sort((left, right) => left.timestamp_secs - right.timestamp_secs)

  const latestTimestamp = sorted[sorted.length - 1]?.timestamp_secs
  const retentionSecs = Math.max(1, retentionHours) * 3600
  let startIdx = 0
  if (latestTimestamp != null) {
    const cutoff = latestTimestamp - retentionSecs
    if (sorted[0]!.timestamp_secs < cutoff) {
      startIdx = lowerBoundByTimestamp(sorted, cutoff)
    }
  }
  const maxStartIdx = Math.max(0, sorted.length - MAX_HISTORY_POINTS)
  if (maxStartIdx > startIdx) {
    startIdx = maxStartIdx
  }

  return startIdx > 0 ? sorted.slice(startIdx) : sorted
}

export function mergeHistoryPoints(
  existing: HistoryPoint[],
  incoming: HistoryPoint[],
  retentionHours: number
): { points: HistoryPoint[], changed: boolean } {
  if (incoming.length === 0) {
    return { points: existing, changed: false }
  }

  if (existing.length > 0) {
    const lastExisting = existing[existing.length - 1]!
    if (incoming.length === 1 && incoming[0]!.timestamp_secs === lastExisting.timestamp_secs) {
      if (historyPointEquals(lastExisting, incoming[0]!)) {
        return { points: existing, changed: false }
      }
      const next = existing.slice()
      next[next.length - 1] = incoming[0]!
      return { points: normalizeHistoryPoints(next, retentionHours), changed: true }
    }

    if (
      incoming[0]!.timestamp_secs > lastExisting.timestamp_secs
      && isHistorySortedAscending(existing)
      && isStrictlyIncreasing(incoming)
    ) {
      const latestTimestamp = incoming[incoming.length - 1]!.timestamp_secs
      const retentionSecs = Math.max(1, retentionHours) * 3600
      const cutoff = latestTimestamp - retentionSecs
      const cutoffIdx = existing[0]!.timestamp_secs < cutoff
        ? lowerBoundByTimestamp(existing, cutoff)
        : 0
      const maxStartIdx = Math.max(0, existing.length + incoming.length - MAX_HISTORY_POINTS)
      const startIdx = Math.max(cutoffIdx, maxStartIdx)
      if (startIdx >= existing.length) {
        return {
          points: normalizeHistoryPoints(incoming, retentionHours),
          changed: true
        }
      }
      return {
        points: existing.slice(startIdx).concat(incoming),
        changed: true
      }
    }
  }

  const byTimestamp = new Map<number, HistoryPoint>()
  for (const point of existing) {
    byTimestamp.set(point.timestamp_secs, point)
  }

  let changed = false
  for (const point of incoming) {
    const previous = byTimestamp.get(point.timestamp_secs)
    if (!previous || !historyPointEquals(previous, point)) {
      byTimestamp.set(point.timestamp_secs, point)
      changed = true
    }
  }

  if (!changed) {
    return { points: existing, changed: false }
  }

  const merged = Array.from(byTimestamp.values()).sort(
    (left, right) => left.timestamp_secs - right.timestamp_secs
  )
  return { points: normalizeHistoryPoints(merged, retentionHours), changed: true }
}

function historyPointEquals(left: HistoryPoint, right: HistoryPoint): boolean {
  return left.timestamp_secs === right.timestamp_secs
    && left.battery_capacity_percent === right.battery_capacity_percent
    && left.runtime_remaining_secs === right.runtime_remaining_secs
    && left.load_percent === right.load_percent
    && left.line_state === right.line_state
}

interface DashboardBanner {
  key: string
  title: string
  detail: string
  icon: string
  tone: UiColor
}

const _useOpenApc = () => {
  const connecting = ref(false)
  const manualRefreshing = ref(false)
  const liveRefreshing = ref(false)
  const pendingActionCounts = ref<Record<string, number>>({})
  const error = ref('')
  const targetError = ref('')
  const actionResult = ref('')
  const lastRefreshAt = ref<number | null>(null)
  const nowMs = ref(Date.now())

  function isActionPending(key: string): boolean {
    return (pendingActionCounts.value[key] ?? 0) > 0
  }

  async function withPendingAction<T>(key: string, fn: () => Promise<T>): Promise<T> {
    pendingActionCounts.value = {
      ...pendingActionCounts.value,
      [key]: (pendingActionCounts.value[key] ?? 0) + 1
    }
    try {
      return await fn()
    } finally {
      const remaining = (pendingActionCounts.value[key] ?? 1) - 1
      if (remaining <= 0) {
        const next = { ...pendingActionCounts.value }
        delete next[key]
        pendingActionCounts.value = next
      } else {
        pendingActionCounts.value = {
          ...pendingActionCounts.value,
          [key]: remaining
        }
      }
    }
  }

  const health = ref<HealthResponse | null>(null)
  const snapshotResponse = ref<SnapshotResponse | null>(null)
  const config = ref<ConfigResponse | null>(null)
  const shutdownTarget = ref<ShutdownTargetResponse | null>(null)
  const history = shallowRef<HistoryResponse | null>(null)

  const {
    tokenDraft,
    rememberKey,
    apiBase,
    apiBaseDraft,
    autoRefresh,
    connected,
    client,
    liveTransport,
    connect,
    disconnect
  } = useOpenApcConnection({
    connecting,
    liveRefreshing,
    pollIntervalSecs: computed(() => config.value?.agent.poll_interval_secs ?? 5),
    refreshAll: () => refreshAll(),
    refreshLiveData: options => refreshLiveData(options),
    onStreamSnapshot: payload => applyStreamSnapshot(payload),
    onStreamHealth: payload => applyStreamHealth(payload),
    onStreamEvent: payload => applyStreamEvent(payload),
    onStreamConfig: payload => applyStreamConfig(payload),
    onStreamResync: () => {
      void refreshLiveData({ includeEvents: true })
    },
    onBrowserResume: () => {
      eventNowSecs.value = Math.floor(Date.now() / 1000)
    },
    clearData: () => clearConnectionData(),
    setError: message => error.value = message
  })
  const eventNowSecs = ref(Math.floor(Date.now() / 1000))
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
    notifyRefreshing,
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
    withPendingAction,
    error,
    actionResult,
    refreshConfigSummary: async () => {
      const requestClient = client.value
      const nextConfig = await requestClient.get<ConfigResponse>('/api/v1/config')
      if (client.value === requestClient) {
        config.value = nextConfig
      }
    }
  })
  const {
    events,
    eventsError,
    eventsRefreshing,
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
    applyStreamEvent,
    eventId,
    isEventRead,
    markEventRead,
    markAllEventsRead,
    deleteEvent,
    deleteAllEvents
  } = useOpenApcEvents(client, canWrite, eventNowSecs)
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
    withPendingAction,
    error,
    actionResult,
    refreshLiveData: options => refreshLiveData(options),
    refreshShutdownTarget: () => refreshShutdownTarget()
  })
  let shutdownClockTimer: number | null = null
  let eventClockTimer: number | null = null
  let refreshAllInFlight: { client: OpenApcApi, promise: Promise<void> } | null = null
  let shutdownTargetInFlight: Promise<void> | null = null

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
      disabled: !canWrite.value
        || snapshot.value?.energy_kwh == null
        || isActionPending('control:energy-reset'),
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
  } = useOpenApcSettings({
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

    const deviceConflicts = health.value?.device_conflicts ?? []
    if (deviceConflicts.length > 0) {
      const processList = deviceConflicts
        .map(item => `${item.process_name} (pid ${item.pid}) on ${item.device_path}`)
        .join(', ')
      const hasUpower = deviceConflicts.some(
        item => item.process_name.toLowerCase() === 'upowerd'
      )
      banners.push({
        key: 'device-conflict',
        title: 'UPS device shared with another process',
        detail: hasUpower
          ? `${processList}. UPower can treat this UPS as a system battery and trigger automatic desktop suspend/hibernate or stale HID status; disable UPower handling for this UPS or mask system sleep targets.`
          : `${processList}. Concurrent UPS access can cause stale status or conflicting power actions.`,
        icon: 'i-lucide-triangle-alert',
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

  watch(
    () => shutdownStatus.value?.kind === 'pending',
    (pending) => {
      if (pending) {
        startShutdownClock()
      } else {
        stopShutdownClock()
      }
    },
    { immediate: true }
  )

  onMounted(() => {
    eventNowSecs.value = Math.floor(Date.now() / 1000)
    eventClockTimer = window.setInterval(() => {
      if (connected.value && document.visibilityState !== 'hidden') {
        eventNowSecs.value = Math.floor(Date.now() / 1000)
      }
    }, 60_000)
  })

  onBeforeUnmount(() => {
    stopShutdownClock()
    if (eventClockTimer != null) {
      window.clearInterval(eventClockTimer)
      eventClockTimer = null
    }
  })

  function clearConnectionData() {
    health.value = null
    snapshotResponse.value = null
    history.value = null
    events.value = []
    eventsError.value = ''
    config.value = null
    authSession.value = null
    clearNotifyConfig()
    clearSettings()
    shutdownTarget.value = null
    shutdownTargetInFlight = null
    targetError.value = ''
    actionResult.value = ''
    confirmPowerOff.value = false
    shutdownSeconds.value = 120
    lastRefreshAt.value = null
  }

  function appendHistoryPoint(point: HistoryPoint) {
    const retentionHours = config.value?.history.retention_hours ?? 24
    if (!history.value) {
      history.value = { points: normalizeHistoryPoints([point], retentionHours) }
      return
    }
    const merged = mergeHistoryPoints(
      history.value.points,
      [point],
      retentionHours
    )
    if (merged.changed) {
      history.value = { points: merged.points }
    }
  }

  function applyStreamSnapshot(payload: StreamSnapshotPayload) {
    health.value = payload.health
    if (payload.snapshot != null) {
      snapshotResponse.value = payload.snapshot
    }
    if (payload.history_point != null) {
      appendHistoryPoint(payload.history_point)
    }
    error.value = ''
    const now = Date.now()
    lastRefreshAt.value = now
    nowMs.value = now
    eventNowSecs.value = Math.floor(now / 1000)
  }

  function applyStreamHealth(payload: StreamHealthPayload) {
    health.value = payload.health
    const now = Date.now()
    lastRefreshAt.value = now
    nowMs.value = now
  }

  function applyStreamConfig(payload: StreamConfigPayload) {
    config.value = payload.config
  }

  async function refreshLiveData(options?: { includeEvents?: boolean }) {
    if (liveRefreshing.value) {
      return
    }
    liveRefreshing.value = true
    const requestClient = client.value
    const existingPoints = history.value?.points ?? []
    const latestPoint = existingPoints[existingPoints.length - 1]
    const historyPath = latestPoint
      ? `/api/v1/ups/history?since_secs=${latestPoint.timestamp_secs}`
      : '/api/v1/ups/history'

    try {
      if (!authSession.value) {
        await refreshAuthSession(requestClient)
      }
      const [healthResult, snapshotResult, historyResult] = await Promise.allSettled([
        requestClient.get<HealthResponse>('/api/v1/health'),
        requestClient.get<SnapshotResponse>('/api/v1/ups/snapshot'),
        requestClient.get<HistoryResponse>(historyPath)
      ])
      if (!connected.value || client.value !== requestClient) {
        return
      }

      const rejected = [healthResult, snapshotResult, historyResult]
        .filter((result): result is PromiseRejectedResult => result.status === 'rejected')
      const unauthorized = rejected.find(
        result => result.reason instanceof ApiError && result.reason.status === 401
      )
      if (unauthorized) {
        error.value = errorMessage(unauthorized.reason)
        disconnect()
        return
      }

      let anyFulfilled = false
      if (healthResult.status === 'fulfilled') {
        health.value = healthResult.value
        anyFulfilled = true
      }
      if (snapshotResult.status === 'fulfilled') {
        snapshotResponse.value = snapshotResult.value
        anyFulfilled = true
      }
      if (historyResult.status === 'fulfilled') {
        const retentionHours = config.value?.history.retention_hours ?? 24
        if (!history.value) {
          history.value = { points: normalizeHistoryPoints(historyResult.value.points, retentionHours) }
        } else {
          const merged = mergeHistoryPoints(
            history.value.points,
            historyResult.value.points,
            retentionHours
          )
          if (merged.changed) {
            history.value = { points: merged.points }
          }
        }
        anyFulfilled = true
      }

      if (anyFulfilled) {
        const now = Date.now()
        lastRefreshAt.value = now
        nowMs.value = now
        eventNowSecs.value = Math.floor(now / 1000)
      }
      error.value = rejected.length > 0 ? errorMessage(rejected[0]!.reason) : ''
    } catch (err) {
      if (!connected.value || client.value !== requestClient) {
        return
      }
      error.value = errorMessage(err)
      if (err instanceof ApiError && err.status === 401) {
        disconnect()
      }
    } finally {
      liveRefreshing.value = false
    }

    if (connected.value && (options?.includeEvents ?? true)) {
      void refreshEvents()
    }
  }

  async function refreshAll(options?: { manual?: boolean }) {
    const requestClient = client.value
    if (refreshAllInFlight && refreshAllInFlight.client === requestClient) {
      return refreshAllInFlight.promise
    }

    const run = (async () => {
      if (options?.manual) {
        manualRefreshing.value = true
      }

      try {
        const hadAuthSession = authSession.value != null
        if (!hadAuthSession) {
          await refreshAuthSession(requestClient)
        }
        if (!connected.value || client.value !== requestClient) {
          return
        }

        const [
          sessionResult,
          healthResult,
          snapshotResult,
          configResult,
          historyResult,
          eventsResult
        ] = await Promise.allSettled([
          hadAuthSession
            ? requestClient.get<AuthSessionResponse>('/api/v1/auth/session')
            : Promise.resolve(authSession.value!),
          requestClient.get<HealthResponse>('/api/v1/health'),
          requestClient.get<SnapshotResponse>('/api/v1/ups/snapshot'),
          requestClient.get<ConfigResponse>('/api/v1/config'),
          requestClient.get<HistoryResponse>('/api/v1/ups/history'),
          refreshEvents({ manual: options?.manual })
        ])

        if (!connected.value || client.value !== requestClient) {
          return
        }

        const coreResults = [sessionResult, healthResult, snapshotResult, configResult, historyResult]
        const rejected = coreResults
          .filter((result): result is PromiseRejectedResult => result.status === 'rejected')
        const unauthorized = rejected.find(
          result => result.reason instanceof ApiError && result.reason.status === 401
        )
        if (unauthorized) {
          error.value = errorMessage(unauthorized.reason)
          disconnect()
          return
        }

        let anyFulfilled = false
        if (sessionResult.status === 'fulfilled' && sessionResult.value) {
          authSession.value = sessionResult.value
          anyFulfilled = true
        }
        if (healthResult.status === 'fulfilled') {
          health.value = healthResult.value
          anyFulfilled = true
        }
        if (snapshotResult.status === 'fulfilled') {
          snapshotResponse.value = snapshotResult.value
          anyFulfilled = true
        }
        if (configResult.status === 'fulfilled') {
          config.value = configResult.value
          anyFulfilled = true
        }
        if (historyResult.status === 'fulfilled') {
          const retentionHours = config.value?.history.retention_hours ?? 24
          history.value = {
            points: normalizeHistoryPoints(historyResult.value.points, retentionHours)
          }
          anyFulfilled = true
        }
        if (eventsResult.status === 'fulfilled') {
          anyFulfilled = true
        }

        if (anyFulfilled) {
          const now = Date.now()
          lastRefreshAt.value = now
          nowMs.value = now
          eventNowSecs.value = Math.floor(now / 1000)
        }
        error.value = rejected.length > 0 ? errorMessage(rejected[0]!.reason) : ''
      } catch (err) {
        if (!connected.value || client.value !== requestClient) {
          return
        }
        error.value = errorMessage(err)
        if (err instanceof ApiError && err.status === 401) {
          disconnect()
        }
      } finally {
        if (options?.manual) {
          manualRefreshing.value = false
        }
      }

      if (connected.value && client.value === requestClient && options?.manual) {
        const secondaryTasks: Array<Promise<unknown>> = []
        if (generalConfigLoaded.value) {
          secondaryTasks.push(refreshGeneralConfigSettings())
        }
        if (settingsLoaded.value) {
          secondaryTasks.push(refreshSettings())
        }
        if (notifyConfig.value != null) {
          secondaryTasks.push(refreshNotifyConfig())
        }
        if (shutdownTarget.value != null) {
          secondaryTasks.push(refreshShutdownTarget())
        }
        if (secondaryTasks.length > 0) {
          void Promise.allSettled(secondaryTasks)
        }
      }
    })()

    const entry = { client: requestClient, promise: run }
    refreshAllInFlight = entry
    void run.finally(() => {
      if (refreshAllInFlight === entry) {
        refreshAllInFlight = null
      }
    })
    return run
  }

  async function refreshAuthSession(requestClient = client.value) {
    const nextSession = await requestClient.get<AuthSessionResponse>('/api/v1/auth/session')
    if (client.value === requestClient) {
      authSession.value = nextSession
    }
  }

  function startShutdownClock() {
    stopShutdownClock()
    nowMs.value = Date.now()
    shutdownClockTimer = window.setInterval(() => {
      nowMs.value = Date.now()
    }, 1000)
  }

  function stopShutdownClock() {
    if (shutdownClockTimer == null) {
      return
    }

    window.clearInterval(shutdownClockTimer)
    shutdownClockTimer = null
  }

  async function refreshShutdownTarget() {
    const requestClient = client.value
    try {
      const nextTarget = await requestClient.get<ShutdownTargetResponse>('/api/v1/ups/shutdown-target')
      if (client.value !== requestClient) {
        return
      }
      shutdownTarget.value = nextTarget
      targetError.value = ''
    } catch (err) {
      if (client.value !== requestClient) {
        return
      }
      targetError.value = errorMessage(err)
      shutdownTarget.value = null
    }
  }

  function ensureShutdownTarget() {
    if (!connected.value || shutdownTarget.value != null) {
      return Promise.resolve()
    }
    if (shutdownTargetInFlight) {
      return shutdownTargetInFlight
    }
    const request = refreshShutdownTarget().finally(() => {
      if (shutdownTargetInFlight === request) {
        shutdownTargetInFlight = null
      }
    })
    shutdownTargetInFlight = request
    return request
  }

  return {
    tokenDraft,
    rememberKey,
    apiBaseDraft,
    connecting,
    manualRefreshing,
    liveRefreshing,
    liveTransport,
    eventsRefreshing,
    settingsRefreshing,
    notifyRefreshing,
    isActionPending,
    error,
    eventsError,
    settingsError,
    powerChuteUnavailableReason,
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
    refreshLiveData,
    refreshGeneralConfigSettings,
    refreshSettings,
    ensureGeneralConfigSettings,
    ensureSettings,
    refreshAllSettings,
    refreshShutdownTarget,
    ensureShutdownTarget,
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
