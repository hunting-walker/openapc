<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'

import { ApiError, OpenApcApi } from './api'
import HistoryChart from './components/HistoryChart.vue'
import type {
  ConfigResponse,
  EventResponse,
  EventsResponse,
  HealthResponse,
  HistoryResponse,
  OutputShutdownResponse,
  SettingResponse,
  SettingWriteResponse,
  SettingsListResponse,
  ShutdownTargetResponse,
  SnapshotResponse,
  TestCommandResponse,
  UpsSnapshot
} from './types'

type View = 'dashboard' | 'events' | 'settings' | 'controls'
type SettingFilter = 'all' | 'available' | 'writable' | 'power'
type EventFilter = 'all' | 'attention' | 'error' | 'warning' | 'success' | 'neutral'
type EventWindow = 'all' | '1h' | '6h' | '24h' | '7d'
type EventKindFilter = 'all' | 'power' | 'battery' | 'runtime' | 'shutdown' | 'communication' | 'info'

const token = ref(sessionStorage.getItem('openapc.token') ?? '')
const tokenDraft = ref(token.value)
const apiBase = ref(sessionStorage.getItem('openapc.apiBase') ?? '')
const apiBaseDraft = ref(apiBase.value)
const activeView = ref<View>('dashboard')
const loading = ref(false)
const error = ref('')
const eventsError = ref('')
const settingsError = ref('')
const targetError = ref('')
const actionResult = ref('')
const lastRefreshAt = ref<number | null>(null)
const autoRefresh = ref(sessionStorage.getItem('openapc.autoRefresh') !== 'false')

const health = ref<HealthResponse | null>(null)
const snapshotResponse = ref<SnapshotResponse | null>(null)
const config = ref<ConfigResponse | null>(null)
const settings = ref<SettingResponse[]>([])
const selectedSetting = ref<SettingResponse | null>(null)
const shutdownTarget = ref<ShutdownTargetResponse | null>(null)
const history = ref<HistoryResponse | null>(null)
const events = ref<EventResponse[]>([])

const settingsQuery = ref('')
const settingsFilter = ref<SettingFilter>('all')
const eventFilter = ref<EventFilter>('all')
const eventWindow = ref<EventWindow>('24h')
const eventKindFilter = ref<EventKindFilter>('all')
const eventQuery = ref('')
const writeValue = ref('')
const shutdownSeconds = ref(120)
const confirmPowerOff = ref(false)

const connected = computed(() => token.value.trim().length > 0)
const client = computed(() => new OpenApcApi(token.value, apiBase.value))
const snapshot = computed<UpsSnapshot | null>(() => snapshotResponse.value?.snapshot ?? null)
const canWrite = computed(() => config.value?.web.allow_writes ?? false)
const canPowerOff = computed(() => config.value?.web.allow_power_off ?? false)
const refreshIntervalMs = computed(() => Math.max(5000, (config.value?.agent.poll_interval_secs ?? 5) * 1000))
let refreshTimer: ReturnType<typeof window.setInterval> | null = null

const activeTitle = computed(() => {
  switch (activeView.value) {
    case 'events':
      return 'Events'
    case 'settings':
      return 'PowerChute settings'
    case 'controls':
      return 'UPS controls'
    default:
      return 'Dashboard'
  }
})

const navItems = computed(() => [
  { id: 'dashboard' as const, label: 'Dashboard', icon: 'i-lucide-layout-dashboard' },
  { id: 'events' as const, label: 'Events', icon: 'i-lucide-bell-ring' },
  { id: 'settings' as const, label: 'Settings', icon: 'i-lucide-sliders-horizontal' },
  { id: 'controls' as const, label: 'Controls', icon: 'i-lucide-power' }
])

const metricCards = computed(() => [{
  label: 'Line state',
  value: lineStateLabel(snapshot.value?.line_state),
  icon: snapshot.value?.line_state === 'online' ? 'i-lucide-plug' : 'i-lucide-battery-warning',
  tone: lineStateTone(snapshot.value?.line_state)
}, {
  label: 'Battery',
  value: formatPercent(snapshot.value?.battery_capacity_percent),
  icon: 'i-lucide-battery-medium',
  tone: batteryTone(snapshot.value?.battery_capacity_percent)
}, {
  label: 'Runtime',
  value: formatDuration(snapshot.value?.runtime_remaining_secs),
  icon: 'i-lucide-clock-3',
  tone: 'neutral'
}, {
  label: 'Load',
  value: formatPercent(snapshot.value?.load_percent),
  icon: 'i-lucide-activity',
  tone: 'neutral'
}, {
  label: 'Driver',
  value: snapshotResponse.value?.driver ?? health.value?.driver ?? '-',
  icon: 'i-lucide-cable',
  tone: 'neutral'
}])

const isLowBattery = computed(() => {
  const value = snapshot.value?.battery_capacity_percent
  return value != null && value <= (config.value?.ups.low_battery_percent ?? 15)
})

const isLowRuntime = computed(() => {
  const value = snapshot.value?.runtime_remaining_secs
  return value != null && value <= (config.value?.ups.low_runtime_secs ?? 300)
})

const dashboardStatus = computed(() => {
  if (!snapshotResponse.value) {
    return {
      label: 'No snapshot',
      detail: health.value?.status === 'ok'
        ? 'Agent is reachable; waiting for the next UPS sample.'
        : 'Connect to an OpenAPC agent to load live UPS telemetry.',
      icon: 'i-lucide-radar',
      tone: 'warning'
    }
  }

  if (snapshot.value?.line_state === 'on_battery') {
    return {
      label: 'On battery',
      detail: `${formatDuration(snapshot.value.runtime_remaining_secs)} remaining at ${formatPercent(snapshot.value.load_percent)} load.`,
      icon: 'i-lucide-battery-warning',
      tone: isLowBattery.value || isLowRuntime.value ? 'error' : 'warning'
    }
  }

  if (isLowBattery.value) {
    return {
      label: 'Low battery',
      detail: `${formatPercent(snapshot.value?.battery_capacity_percent)} is at or below the configured threshold.`,
      icon: 'i-lucide-battery-low',
      tone: 'error'
    }
  }

  if (isLowRuntime.value) {
    return {
      label: 'Low runtime',
      detail: `${formatDuration(snapshot.value?.runtime_remaining_secs)} is at or below the configured threshold.`,
      icon: 'i-lucide-clock-alert',
      tone: 'error'
    }
  }

  return {
    label: lineStateLabel(snapshot.value?.line_state),
    detail: `${snapshot.value?.model ?? 'UPS'} is reporting stable utility power.`,
    icon: 'i-lucide-circle-check',
    tone: lineStateTone(snapshot.value?.line_state)
  }
})

const healthTone = computed(() => health.value?.status === 'ok' ? 'success' : 'warning')

const settingsStats = computed(() => {
  const available = settings.value.filter((setting) => setting.available).length
  const writable = settings.value.filter((setting) => setting.access !== 'read').length
  const powerControl = settings.value.filter((setting) => setting.domain === 'power-control').length
  return {
    total: settings.value.length,
    available,
    writable,
    powerControl,
    unavailable: Math.max(0, settings.value.length - available)
  }
})

const powerSettings = computed(() => {
  return settings.value
    .filter((setting) => setting.domain === 'power-control' || setting.access !== 'read')
    .slice(0, 6)
})

const protectionCards = computed(() => [{
  label: 'Low battery',
  value: config.value ? `${config.value.ups.low_battery_percent}%` : '-',
  current: formatPercent(snapshot.value?.battery_capacity_percent),
  icon: 'i-lucide-battery-low',
  tone: isLowBattery.value ? 'error' : 'neutral'
}, {
  label: 'Low runtime',
  value: formatDuration(config.value?.ups.low_runtime_secs),
  current: formatDuration(snapshot.value?.runtime_remaining_secs),
  icon: 'i-lucide-clock-alert',
  tone: isLowRuntime.value ? 'error' : 'neutral'
}, {
  label: 'Host shutdown',
  value: config.value?.shutdown.execute ? 'Armed' : 'Dry-run',
  current: formatDuration(config.value?.shutdown.delay_secs),
  icon: 'i-lucide-power',
  tone: config.value?.shutdown.execute ? 'warning' : 'neutral'
}, {
  label: 'UPS output',
  value: config.value?.ups.turn_off_on_shutdown ? 'Scheduled' : 'Manual',
  current: formatDuration(config.value?.ups.turn_off_delay_secs),
  icon: 'i-lucide-plug-zap',
  tone: config.value?.ups.turn_off_on_shutdown ? 'warning' : 'neutral'
}])

const quickActions = computed(() => [{
  label: 'Self-test',
  icon: 'i-lucide-stethoscope',
  disabled: !canWrite.value,
  tone: canWrite.value ? 'primary' : 'neutral',
  onClick: () => runTestCommand('self-test')
}, {
  label: 'Calibration',
  icon: 'i-lucide-gauge',
  disabled: !canWrite.value,
  tone: canWrite.value ? 'primary' : 'neutral',
  onClick: () => runTestCommand('runtime-calibration')
}, {
  label: 'Output off',
  icon: 'i-lucide-power-off',
  disabled: !canPowerOff.value,
  tone: canPowerOff.value ? 'warning' : 'neutral',
  onClick: () => {
    activeView.value = 'controls'
  }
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
    const matchesQuery = !query || [setting.name, setting.target, setting.domain, setting.decoded ?? '']
      .some((value) => value.toLowerCase().includes(query))
    const matchesFilter = settingsFilter.value === 'all'
      || (settingsFilter.value === 'available' && setting.available)
      || (settingsFilter.value === 'writable' && setting.access !== 'read')
      || (settingsFilter.value === 'power' && setting.domain === 'power-control')
    return matchesQuery && matchesFilter
  })
})

const filteredEvents = computed(() => {
  const query = eventQuery.value.trim().toLowerCase()
  return events.value.filter((event) => {
    const matchesSeverity = eventFilter.value === 'all'
      || (eventFilter.value === 'attention' && (event.severity === 'error' || event.severity === 'warning'))
      || event.severity === eventFilter.value
    const matchesKind = eventKindMatchesFilter(event, eventKindFilter.value)
    const matchesQuery = !query
      || event.kind.toLowerCase().includes(query)
      || event.message.toLowerCase().includes(query)
    return matchesSeverity && matchesKind && matchesQuery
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

const eventStats = computed(() => {
  const total = events.value.length
  const errors = events.value.filter((event) => event.severity === 'error').length
  const warnings = events.value.filter((event) => event.severity === 'warning').length
  const last = events.value.at(-1)
  return {
    total,
    attention: errors + warnings,
    errors,
    last: last ? formatTime(last.timestamp_secs) : '-'
  }
})

const displayedEvents = computed(() => [...filteredEvents.value].reverse())

const selectedSettingCanWrite = computed(() => {
  return Boolean(selectedSetting.value && canWrite.value && selectedSetting.value.access !== 'read')
})

onMounted(() => {
  if (connected.value) {
    void refreshAll()
  }
  startAutoRefresh()
})

onBeforeUnmount(() => {
  stopAutoRefresh()
})

watch([connected, autoRefresh, refreshIntervalMs], () => {
  sessionStorage.setItem('openapc.autoRefresh', autoRefresh.value ? 'true' : 'false')
  startAutoRefresh()
})

watch([eventFilter, eventWindow], () => {
  if (connected.value && activeView.value === 'events') {
    void refreshEvents()
  }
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
  settings.value = []
  selectedSetting.value = null
  shutdownTarget.value = null
  lastRefreshAt.value = null
  activeView.value = 'dashboard'
  stopAutoRefresh()
}

async function refreshAll() {
  loading.value = true
  error.value = ''
  eventsError.value = ''
  settingsError.value = ''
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
  } catch (err) {
    error.value = errorMessage(err)
    if (err instanceof ApiError && err.status === 401) {
      disconnect()
    }
  }

  if (connected.value) {
    await Promise.all([refreshSettings(), refreshShutdownTarget(), refreshEvents()])
  }
  loading.value = false
}

function startAutoRefresh() {
  stopAutoRefresh()
  if (!connected.value || !autoRefresh.value) {
    return
  }

  refreshTimer = window.setInterval(() => {
    if (!loading.value) {
      void refreshAll()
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

async function refreshSettings() {
  try {
    const response = await client.value.get<SettingsListResponse>('/api/v1/powerchute/settings')
    settings.value = response.settings
    if (selectedSetting.value) {
      selectedSetting.value = settings.value.find((item) => item.name === selectedSetting.value?.name) ?? null
    }
  } catch (err) {
    settingsError.value = errorMessage(err)
    settings.value = []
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
    if (eventSinceSecs.value != null) {
      params.set('since_secs', String(eventSinceSecs.value))
    }
    if (eventFilter.value !== 'all' && eventFilter.value !== 'attention') {
      params.set('severity', eventFilter.value)
    }
    const response = await client.value.get<EventsResponse>(`/api/v1/events?${params}`)
    events.value = response.events
  } catch (err) {
    eventsError.value = errorMessage(err)
    events.value = []
  }
}

function selectSetting(setting: SettingResponse) {
  selectedSetting.value = setting
  writeValue.value = setting.decoded ?? setting.value?.toString() ?? ''
  activeView.value = 'settings'
}

async function writeSelectedSetting() {
  if (!selectedSetting.value) {
    return
  }

  actionResult.value = ''
  loading.value = true
  try {
    const response = await client.value.put<SettingWriteResponse>(
      `/api/v1/powerchute/settings/${encodeURIComponent(selectedSetting.value.name)}`,
      { value: writeValue.value }
    )
    actionResult.value = `${response.name} set to ${response.decoded}`
    await refreshSettings()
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

function errorMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

function lineStateLabel(value: UpsSnapshot['line_state'] | undefined): string {
  switch (value) {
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

function lineStateTone(value: UpsSnapshot['line_state'] | undefined): string {
  if (value === 'online') {
    return 'success'
  }
  if (value === 'on_battery') {
    return 'warning'
  }
  return 'neutral'
}

function batteryTone(value: number | null | undefined): string {
  if (value == null) {
    return 'neutral'
  }
  if (value <= (config.value?.ups.low_battery_percent ?? 15)) {
    return 'error'
  }
  if (value <= 40) {
    return 'warning'
  }
  return 'success'
}

function eventKindLabel(value: string): string {
  return value
    .split('_')
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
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
    case 'communication_lost':
      return 'i-lucide-wifi-off'
    case 'shutdown_scheduled':
      return 'i-lucide-calendar-clock'
    case 'shutdown_started':
      return 'i-lucide-power'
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
      return event.kind === 'runtime_low'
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
</script>

<template>
  <UApp>
    <main v-if="!connected" class="min-h-screen flex items-center justify-center p-6 bg-muted">
      <UCard class="w-full max-w-md">
        <template #header>
          <div class="flex items-center gap-3">
            <img src="/openapc-logo.svg" alt="OpenAPC" class="size-10 rounded-md">
            <div>
              <h1 class="text-lg font-semibold text-highlighted">OpenAPC</h1>
              <p class="text-sm text-muted">Local UPS dashboard</p>
            </div>
          </div>
        </template>

        <form class="space-y-4" @submit.prevent="connect">
          <UFormField label="API base">
            <UInput v-model="apiBaseDraft" placeholder="same origin" icon="i-lucide-server" />
          </UFormField>
          <UFormField label="Bearer token">
            <UInput v-model="tokenDraft" type="password" icon="i-lucide-key-round" autofocus />
          </UFormField>
          <UAlert v-if="error" color="error" variant="soft" icon="i-lucide-circle-alert" :title="error" />
          <UButton type="submit" block icon="i-lucide-log-in" :loading="loading">Connect</UButton>
        </form>
      </UCard>
    </main>

    <UDashboardGroup v-else unit="rem" storage="local">
      <UDashboardSidebar id="openapc-sidebar" collapsible resizable class="bg-elevated/30">
        <template #header="{ collapsed }">
          <div class="flex items-center gap-3 px-2 py-1 min-h-10">
            <img src="/openapc-logo.svg" alt="OpenAPC" class="size-8 rounded-md shrink-0">
            <div v-if="!collapsed" class="min-w-0">
              <div class="font-semibold text-highlighted leading-tight">OpenAPC</div>
              <div class="text-xs text-muted truncate">{{ health?.version ?? '0.1.0' }}</div>
            </div>
          </div>
        </template>

        <template #default="{ collapsed }">
          <div class="space-y-1 px-2">
            <UTooltip v-for="item in navItems" :key="item.id" :text="item.label" :disabled="!collapsed">
              <UButton
                :icon="item.icon"
                :label="collapsed ? undefined : item.label"
                :variant="activeView === item.id ? 'soft' : 'ghost'"
                color="neutral"
                block
                class="justify-start"
                @click="activeView = item.id"
              />
            </UTooltip>
          </div>
        </template>

        <template #footer="{ collapsed }">
          <div class="space-y-2 px-2 pb-2">
            <UBadge
              v-if="!collapsed"
              :color="snapshot?.line_state === 'online' ? 'success' : snapshot?.line_state === 'on_battery' ? 'warning' : 'neutral'"
              variant="soft"
              class="w-full justify-center"
            >
              {{ lineStateLabel(snapshot?.line_state) }}
            </UBadge>
            <UButton
              icon="i-lucide-log-out"
              :label="collapsed ? undefined : 'Disconnect'"
              color="neutral"
              variant="ghost"
              block
              class="justify-start"
              @click="disconnect"
            />
          </div>
        </template>
      </UDashboardSidebar>

      <UDashboardPanel id="openapc-main">
        <template #header>
          <UDashboardNavbar :title="activeTitle" :ui="{ right: 'gap-2' }">
            <template #leading>
              <UDashboardSidebarCollapse />
            </template>
            <template #right>
              <UBadge color="neutral" variant="subtle">{{ health?.api_version ?? 'v1' }}</UBadge>
              <UTooltip text="Refresh">
                <UButton icon="i-lucide-refresh-cw" color="neutral" variant="ghost" square :loading="loading" @click="refreshAll" />
              </UTooltip>
            </template>
          </UDashboardNavbar>
          <UDashboardToolbar>
            <template #left>
              <div class="flex flex-wrap items-center gap-x-4 gap-y-2 text-sm text-muted">
                <div class="flex items-center gap-2">
                  <UIcon name="i-lucide-clock" class="size-4" />
                  <span>{{ formatTime(snapshotResponse?.timestamp_secs) }}</span>
                </div>
                <div class="flex items-center gap-2">
                  <UIcon name="i-lucide-refresh-cw" class="size-4" />
                  <span>{{ lastRefreshLabel }}</span>
                </div>
                <div class="hidden items-center gap-2 lg:flex">
                  <UIcon name="i-lucide-server" class="size-4" />
                  <span>{{ apiBaseLabel }}</span>
                </div>
              </div>
            </template>
            <template #right>
              <UCheckbox v-model="autoRefresh" label="Live refresh" />
            </template>
          </UDashboardToolbar>
        </template>

        <template #body>
          <div class="space-y-6">
            <UAlert v-if="error" color="error" variant="soft" icon="i-lucide-circle-alert" :title="error" />
            <UAlert v-if="actionResult" color="success" variant="soft" icon="i-lucide-circle-check" :title="actionResult" />

            <section v-if="activeView === 'dashboard'" class="space-y-6">
              <div class="dashboard-shell">
                <div class="dashboard-status">
                  <div class="flex items-center justify-between gap-4">
                    <UBadge :color="dashboardStatus.tone" variant="soft" size="lg" square>
                      <UIcon :name="dashboardStatus.icon" class="size-5" />
                    </UBadge>
                    <UBadge :color="healthTone" variant="subtle">{{ health?.status ?? 'unknown' }}</UBadge>
                  </div>
                  <div class="min-w-0">
                    <div class="text-sm font-medium text-muted">Current state</div>
                    <h1 class="mt-2 text-3xl font-semibold tracking-normal text-highlighted">{{ dashboardStatus.label }}</h1>
                    <p class="mt-2 text-sm leading-6 text-muted">{{ dashboardStatus.detail }}</p>
                  </div>
                  <div class="grid gap-3 sm:grid-cols-3">
                    <div class="status-chip">
                      <span class="text-muted">Model</span>
                      <strong>{{ snapshot?.model ?? '-' }}</strong>
                    </div>
                    <div class="status-chip">
                      <span class="text-muted">Driver</span>
                      <strong>{{ snapshotResponse?.driver ?? health?.driver ?? '-' }}</strong>
                    </div>
                    <div class="status-chip">
                      <span class="text-muted">Poll</span>
                      <strong>{{ config?.agent.poll_interval_secs ?? '-' }}s</strong>
                    </div>
                  </div>
                </div>

                <div class="dashboard-actions">
                  <div class="flex items-center justify-between gap-3">
                    <div>
                      <h2 class="text-sm font-semibold text-highlighted">Operations</h2>
                      <p class="text-sm text-muted">Writes {{ canWrite ? 'enabled' : 'disabled' }}</p>
                    </div>
                    <UBadge :color="canPowerOff ? 'warning' : 'neutral'" variant="soft">
                      power-off {{ canPowerOff ? 'enabled' : 'locked' }}
                    </UBadge>
                  </div>
                  <div class="grid gap-2">
                    <UButton
                      v-for="action in quickActions"
                      :key="action.label"
                      :icon="action.icon"
                      :color="action.tone"
                      :disabled="action.disabled"
                      variant="soft"
                      block
                      class="justify-start"
                      :loading="loading"
                      @click="action.onClick()"
                    >
                      {{ action.label }}
                    </UButton>
                  </div>
                </div>
              </div>

              <div class="metric-grid">
                <UCard v-for="metric in metricCards" :key="metric.label">
                  <div class="flex items-start justify-between gap-3">
                    <div class="min-w-0">
                      <div class="text-sm text-muted">{{ metric.label }}</div>
                      <div class="mt-1 text-2xl font-semibold text-highlighted truncate">{{ metric.value }}</div>
                    </div>
                    <UBadge :color="metric.tone" variant="soft" size="lg" square>
                      <UIcon :name="metric.icon" class="size-5" />
                    </UBadge>
                  </div>
                </UCard>
              </div>

              <div v-if="history && history.points.length > 1" class="grid gap-4 md:grid-cols-3">
                <UCard>
                  <template #header>
                    <div class="flex items-center gap-2">
                      <UIcon name="i-lucide-battery-medium" class="size-4 text-muted" />
                      <h3 class="text-sm font-semibold text-highlighted">Battery</h3>
                    </div>
                  </template>
                  <HistoryChart :history="history.points" metric="battery" />
                </UCard>
                <UCard>
                  <template #header>
                    <div class="flex items-center gap-2">
                      <UIcon name="i-lucide-activity" class="size-4 text-muted" />
                      <h3 class="text-sm font-semibold text-highlighted">Load</h3>
                    </div>
                  </template>
                  <HistoryChart :history="history.points" metric="load" />
                </UCard>
                <UCard>
                  <template #header>
                    <div class="flex items-center gap-2">
                      <UIcon name="i-lucide-clock-3" class="size-4 text-muted" />
                      <h3 class="text-sm font-semibold text-highlighted">Runtime</h3>
                    </div>
                  </template>
                  <HistoryChart :history="history.points" metric="runtime" />
                </UCard>
              </div>

              <div class="grid gap-4 2xl:grid-cols-[minmax(0,1.2fr)_minmax(24rem,0.8fr)]">
                <div class="space-y-4 min-w-0">
                  <UCard>
                    <template #header>
                      <div class="flex items-center justify-between gap-3">
                        <h2 class="font-semibold text-highlighted">Protection policy</h2>
                        <UBadge :color="config?.shutdown.execute ? 'warning' : 'neutral'" variant="soft">
                          {{ config?.shutdown.execute ? 'armed' : 'dry-run' }}
                        </UBadge>
                      </div>
                    </template>
                    <div class="grid gap-3 md:grid-cols-2 xl:grid-cols-4">
                      <div v-for="card in protectionCards" :key="card.label" class="policy-tile">
                        <div class="flex items-center justify-between gap-3">
                          <UIcon :name="card.icon" class="size-5 text-muted" />
                          <UBadge :color="card.tone" variant="soft">{{ card.value }}</UBadge>
                        </div>
                        <div>
                          <div class="text-sm text-muted">{{ card.label }}</div>
                          <div class="mt-1 text-lg font-semibold text-highlighted">{{ card.current }}</div>
                        </div>
                      </div>
                    </div>
                  </UCard>

                  <UCard>
                    <template #header>
                      <div class="flex items-center justify-between gap-3">
                        <h2 class="font-semibold text-highlighted">PowerChute capability</h2>
                        <UButton icon="i-lucide-arrow-right" color="neutral" variant="ghost" square @click="activeView = 'settings'" />
                      </div>
                    </template>
                    <div class="grid gap-3 sm:grid-cols-4">
                      <div class="capability-stat">
                        <span>Total</span>
                        <strong>{{ settingsStats.total }}</strong>
                      </div>
                      <div class="capability-stat">
                        <span>Available</span>
                        <strong>{{ settingsStats.available }}</strong>
                      </div>
                      <div class="capability-stat">
                        <span>Writable</span>
                        <strong>{{ settingsStats.writable }}</strong>
                      </div>
                      <div class="capability-stat">
                        <span>Power</span>
                        <strong>{{ settingsStats.powerControl }}</strong>
                      </div>
                    </div>

                    <div class="mt-4 divide-y divide-default">
                      <button
                        v-for="setting in powerSettings"
                        :key="setting.name"
                        class="capability-row"
                        @click="selectSetting(setting)"
                      >
                        <span class="min-w-0">
                          <span class="block truncate font-medium text-highlighted">{{ setting.name }}</span>
                          <span class="block truncate text-sm text-muted">{{ setting.target }}</span>
                        </span>
                        <UBadge :color="setting.available ? 'success' : 'neutral'" variant="soft">
                          {{ setting.decoded ?? setting.value ?? (setting.available ? 'available' : 'missing') }}
                        </UBadge>
                      </button>
                    </div>
                  </UCard>
                </div>

                <div class="space-y-4 min-w-0">
                  <UCard>
                    <template #header>
                      <div class="flex items-center justify-between gap-3">
                        <h2 class="font-semibold text-highlighted">UPS identity</h2>
                        <UBadge color="neutral" variant="subtle">{{ config?.ups.driver ?? '-' }}</UBadge>
                      </div>
                    </template>
                    <dl class="dashboard-dl">
                      <dt>Model</dt>
                      <dd>{{ snapshot?.model ?? '-' }}</dd>
                      <dt>Serial</dt>
                      <dd>{{ snapshot?.serial ?? '-' }}</dd>
                      <dt>Raw status</dt>
                      <dd>{{ snapshot?.raw_status ?? '-' }}</dd>
                      <dt>USB device</dt>
                      <dd>{{ config?.ups.usb_device ?? '-' }}</dd>
                      <dt>Serial port</dt>
                      <dd>{{ config?.ups.serial_port ?? '-' }}</dd>
                    </dl>
                  </UCard>

                  <UCard>
                    <template #header>
                      <h2 class="font-semibold text-highlighted">API policy</h2>
                    </template>
                    <dl class="dashboard-dl">
                      <dt>Bind</dt>
                      <dd>{{ config?.web.bind ?? '-' }}</dd>
                      <dt>Token</dt>
                      <dd>{{ config?.web.token_configured ? 'configured' : 'missing' }}</dd>
                      <dt>Writes</dt>
                      <dd>{{ canWrite ? 'enabled' : 'disabled' }}</dd>
                      <dt>Output shutdown</dt>
                      <dd>{{ canPowerOff ? 'enabled' : 'disabled' }}</dd>
                    </dl>
                  </UCard>
                </div>
              </div>
            </section>

            <section v-else-if="activeView === 'events'" class="space-y-4">
              <div class="grid gap-4 md:grid-cols-4">
                <UCard>
                  <div class="event-stat">
                    <UIcon name="i-lucide-list" class="size-5 text-muted" />
                    <span>Total</span>
                    <strong>{{ eventStats.total }}</strong>
                  </div>
                </UCard>
                <UCard>
                  <div class="event-stat">
                    <UIcon name="i-lucide-triangle-alert" class="size-5 text-warning" />
                    <span>Attention</span>
                    <strong>{{ eventStats.attention }}</strong>
                  </div>
                </UCard>
                <UCard>
                  <div class="event-stat">
                    <UIcon name="i-lucide-circle-alert" class="size-5 text-error" />
                    <span>Errors</span>
                    <strong>{{ eventStats.errors }}</strong>
                  </div>
                </UCard>
                <UCard>
                  <div class="event-stat">
                    <UIcon name="i-lucide-clock" class="size-5 text-muted" />
                    <span>Latest</span>
                    <strong>{{ eventStats.last }}</strong>
                  </div>
                </UCard>
              </div>

              <div class="grid gap-2 sm:grid-cols-2 lg:grid-cols-[minmax(12rem,1.1fr)_10rem_10rem_10rem_auto] lg:items-center">
                <UInput v-model="eventQuery" icon="i-lucide-search" placeholder="Search events" />
                <select v-model="eventWindow" class="event-select">
                  <option value="1h">Last hour</option>
                  <option value="6h">Last 6 hours</option>
                  <option value="24h">Last 24 hours</option>
                  <option value="7d">Last 7 days</option>
                  <option value="all">All retained</option>
                </select>
                <select v-model="eventFilter" class="event-select">
                  <option value="all">All events</option>
                  <option value="attention">Needs attention</option>
                  <option value="error">Errors</option>
                  <option value="warning">Warnings</option>
                  <option value="success">Recovered</option>
                  <option value="neutral">Info</option>
                </select>
                <select v-model="eventKindFilter" class="event-select">
                  <option value="all">All types</option>
                  <option value="power">Power state</option>
                  <option value="battery">Battery</option>
                  <option value="runtime">Runtime</option>
                  <option value="shutdown">Shutdown</option>
                  <option value="communication">Communication</option>
                  <option value="info">Info</option>
                </select>
                <UBadge color="neutral" variant="subtle" class="justify-center whitespace-nowrap">
                  {{ displayedEvents.length }} shown · {{ eventWindowLabel }}
                </UBadge>
              </div>

              <UAlert v-if="eventsError" color="warning" variant="soft" icon="i-lucide-triangle-alert" :title="eventsError" />

              <div class="overflow-hidden rounded-lg border border-default bg-default">
                <div v-if="displayedEvents.length === 0" class="grid min-h-52 place-items-center p-8 text-center">
                  <div class="space-y-2">
                    <UIcon name="i-lucide-bell" class="mx-auto size-10 text-dimmed" />
                    <div class="font-medium text-highlighted">No events</div>
                    <div class="text-sm text-muted">Events appear after the agent records power, runtime, shutdown, or communication changes.</div>
                  </div>
                </div>
                <div v-else class="divide-y divide-default">
                  <article
                    v-for="event in displayedEvents"
                    :key="`${event.timestamp_secs}-${event.kind}-${event.message}`"
                    class="event-row"
                    :class="eventBorderClass(event)"
                  >
                    <UBadge :color="event.severity" variant="soft" size="lg" square>
                      <UIcon :name="eventIcon(event)" class="size-5" />
                    </UBadge>
                    <div class="min-w-0">
                      <div class="flex flex-wrap items-center gap-x-3 gap-y-1">
                        <h3 class="font-semibold text-highlighted">{{ eventKindLabel(event.kind) }}</h3>
                        <UBadge :color="event.severity" variant="subtle">{{ event.severity }}</UBadge>
                        <time class="text-xs text-muted">{{ formatTime(event.timestamp_secs) }}</time>
                      </div>
                      <p class="mt-1 text-sm text-toned break-words">{{ event.message }}</p>
                    </div>
                  </article>
                </div>
              </div>
            </section>

            <section v-else-if="activeView === 'settings'" class="grid gap-4 xl:grid-cols-[minmax(0,1fr)_24rem]">
              <div class="space-y-4 min-w-0">
                <div class="flex flex-col gap-3 sm:flex-row sm:items-center">
                  <UInput v-model="settingsQuery" icon="i-lucide-search" placeholder="Search settings" class="sm:max-w-sm" />
                  <select v-model="settingsFilter" class="h-9 rounded-md border border-default bg-default px-3 text-sm text-highlighted">
                    <option value="all">All</option>
                    <option value="available">Available</option>
                    <option value="writable">Writable</option>
                    <option value="power">Power control</option>
                  </select>
                  <UButton icon="i-lucide-refresh-cw" color="neutral" variant="soft" :loading="loading" @click="refreshSettings">Refresh</UButton>
                </div>

                <UAlert v-if="settingsError" color="warning" variant="soft" icon="i-lucide-triangle-alert" :title="settingsError" />

                <div class="overflow-hidden rounded-lg border border-default bg-default">
                  <div class="overflow-x-auto">
                    <table class="settings-table">
                      <thead>
                        <tr>
                          <th class="w-[16rem]">Name</th>
                          <th class="w-[10rem]">Domain</th>
                          <th class="w-[8rem]">Access</th>
                          <th>Value</th>
                        </tr>
                      </thead>
                      <tbody>
                        <tr v-for="setting in filteredSettings" :key="setting.name">
                          <td>
                            <button class="font-medium text-highlighted hover:text-primary truncate max-w-full" @click="selectSetting(setting)">
                              {{ setting.name }}
                            </button>
                          </td>
                          <td>{{ setting.domain }}</td>
                          <td>
                            <UBadge :color="setting.access === 'read' ? 'neutral' : setting.risk === 'power' ? 'warning' : 'primary'" variant="soft">
                              {{ setting.access }}
                            </UBadge>
                          </td>
                          <td class="truncate">
                            <span v-if="setting.available">{{ setting.decoded ?? setting.value }}</span>
                            <span v-else class="text-muted">Unavailable</span>
                          </td>
                        </tr>
                      </tbody>
                    </table>
                  </div>
                </div>
              </div>

              <UCard>
                <template #header>
                  <div class="flex items-center justify-between gap-3">
                    <h2 class="font-semibold text-highlighted truncate">{{ selectedSetting?.name ?? 'Selection' }}</h2>
                    <UBadge v-if="selectedSetting" :color="selectedSetting.available ? 'success' : 'neutral'" variant="soft">
                      {{ selectedSetting.available ? 'available' : 'missing' }}
                    </UBadge>
                  </div>
                </template>

                <div v-if="selectedSetting" class="space-y-4">
                  <dl class="grid grid-cols-[6rem_1fr] gap-x-4 gap-y-3 text-sm">
                    <dt class="text-muted">Target</dt>
                    <dd class="text-highlighted break-all">{{ selectedSetting.target }}</dd>
                    <dt class="text-muted">Risk</dt>
                    <dd class="text-highlighted">{{ selectedSetting.risk }}</dd>
                    <dt class="text-muted">Kind</dt>
                    <dd class="text-highlighted">{{ selectedSetting.value_kind }}</dd>
                    <dt class="text-muted">Values</dt>
                    <dd class="text-highlighted break-words">{{ selectedSetting.allowed_values ?? selectedSetting.unit ?? '-' }}</dd>
                    <dt class="text-muted">Current</dt>
                    <dd class="text-highlighted">{{ selectedSetting.decoded ?? selectedSetting.value ?? '-' }}</dd>
                  </dl>

                  <div v-if="selectedSetting.access !== 'read'" class="space-y-3 border-t border-default pt-4">
                    <UFormField label="Value">
                      <UInput v-model="writeValue" :disabled="!selectedSettingCanWrite" />
                    </UFormField>
                    <UButton icon="i-lucide-save" :disabled="!selectedSettingCanWrite" :loading="loading" @click="writeSelectedSetting">
                      Write setting
                    </UButton>
                    <UAlert v-if="!canWrite" color="neutral" variant="soft" icon="i-lucide-lock" title="API writes disabled" />
                  </div>
                </div>

                <UAlert v-else color="neutral" variant="soft" icon="i-lucide-mouse-pointer-click" title="No setting selected" />
              </UCard>
            </section>

            <section v-else class="space-y-6">
              <div class="grid gap-4 lg:grid-cols-3">
                <UCard>
                  <template #header>
                    <div class="flex items-center gap-2">
                      <UIcon name="i-lucide-stethoscope" class="size-5 text-primary" />
                      <h2 class="font-semibold text-highlighted">Self-test</h2>
                    </div>
                  </template>
                  <UButton icon="i-lucide-play" :disabled="!canWrite" :loading="loading" @click="runTestCommand('self-test')">
                    Start
                  </UButton>
                </UCard>

                <UCard>
                  <template #header>
                    <div class="flex items-center gap-2">
                      <UIcon name="i-lucide-gauge" class="size-5 text-primary" />
                      <h2 class="font-semibold text-highlighted">Runtime calibration</h2>
                    </div>
                  </template>
                  <div class="flex flex-wrap gap-2">
                    <UButton icon="i-lucide-play" :disabled="!canWrite" :loading="loading" @click="runTestCommand('runtime-calibration')">
                      Start
                    </UButton>
                    <UButton icon="i-lucide-square" color="neutral" variant="soft" :disabled="!canWrite" :loading="loading" @click="runTestCommand('abort-runtime-calibration')">
                      Abort
                    </UButton>
                  </div>
                </UCard>

                <UCard>
                  <template #header>
                    <div class="flex items-center gap-2">
                      <UIcon name="i-lucide-power" class="size-5 text-warning" />
                      <h2 class="font-semibold text-highlighted">Output shutdown</h2>
                    </div>
                  </template>
                  <div class="space-y-3">
                    <UFormField label="Delay seconds">
                      <UInput v-model="shutdownSeconds" type="number" min="0" :disabled="!canPowerOff" />
                    </UFormField>
                    <UCheckbox v-model="confirmPowerOff" label="Confirm output shutdown" :disabled="!canPowerOff" />
                    <UButton icon="i-lucide-power-off" color="warning" :disabled="!canPowerOff || !confirmPowerOff" :loading="loading" @click="scheduleOutputShutdown">
                      Schedule
                    </UButton>
                  </div>
                </UCard>
              </div>

              <div class="grid gap-4 lg:grid-cols-2">
                <UCard>
                  <template #header>
                    <h2 class="font-semibold text-highlighted">API policy</h2>
                  </template>
                  <dl class="grid grid-cols-[12rem_1fr] gap-x-4 gap-y-3 text-sm">
                    <dt class="text-muted">Writes</dt>
                    <dd><UBadge :color="canWrite ? 'success' : 'neutral'" variant="soft">{{ canWrite ? 'enabled' : 'disabled' }}</UBadge></dd>
                    <dt class="text-muted">Output shutdown</dt>
                    <dd><UBadge :color="canPowerOff ? 'warning' : 'neutral'" variant="soft">{{ canPowerOff ? 'enabled' : 'disabled' }}</UBadge></dd>
                    <dt class="text-muted">Shutdown target</dt>
                    <dd class="text-highlighted break-all">{{ shutdownTarget?.target ?? '-' }}</dd>
                    <dt class="text-muted">Target value</dt>
                    <dd class="text-highlighted">{{ shutdownTarget?.current ?? '-' }}</dd>
                  </dl>
                </UCard>

                <UAlert v-if="targetError" color="warning" variant="soft" icon="i-lucide-triangle-alert" :title="targetError" />
              </div>
            </section>
          </div>
        </template>
      </UDashboardPanel>
    </UDashboardGroup>
  </UApp>
</template>
