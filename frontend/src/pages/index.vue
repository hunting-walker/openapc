<script setup lang="ts">
import { computed, defineAsyncComponent, ref, watch } from 'vue'
import { useDashboard } from '../composables/useDashboard'
import { useOpenApc } from '../composables/useOpenApc'
import type { HistoryPoint } from '../types/openapc'
import { isHistorySortedAscending, lowerBoundByTimestamp } from '../utils/chart'

const HomeChart = defineAsyncComponent(() => import('../components/home/HomeChart.vue'))

type ChartWindow = '15m' | '1h' | '6h' | '24h' | 'all'
type ChartSeriesKey = 'battery' | 'load' | 'runtime'
type ChartSplitTwoMode = 'single-combined' | 'single-single'
type ChartSplitThreeLayout = 'large-small' | 'stacked'

const { isNotificationsSlideoverOpen } = useDashboard()
const {
  connected,
  manualRefreshing,
  liveTransport,
  actionResult,
  autoRefresh,
  health,
  snapshotResponse,
  snapshot,
  config,
  history,
  metricCards,
  dashboardStatus,
  dashboardBanners,
  healthTone,
  settingsStats,
  powerSettings,
  protectionCards,
  unreadEventCount,
  lastRefreshLabel,
  apiBaseLabel,
  ensureSettings,
  refreshAll,
  selectSetting,
  settingValue,
  formatTime
} = useOpenApc()

watch(
  [connected, () => config.value?.ups.driver],
  ([isConnected, driver]) => {
    if (isConnected && driver === 'usb') {
      void ensureSettings()
    }
  },
  { immediate: true }
)

const chartWindow = ref<ChartWindow>('1h')
const chartPanelCount = ref(1)
const chartSplitTwoMode = ref<ChartSplitTwoMode>('single-combined')
const chartSplitThreeLayout = ref<ChartSplitThreeLayout>('large-small')
const chartSeriesOrder = ref<ChartSeriesKey[]>(['battery', 'load', 'runtime'])

const chartWindowItems = [{
  label: 'Last 15 minutes',
  value: '15m'
}, {
  label: 'Last hour',
  value: '1h'
}, {
  label: 'Last 6 hours',
  value: '6h'
}, {
  label: 'Last 24 hours',
  value: '24h'
}, {
  label: 'All retained',
  value: 'all'
}]

const chartPanelItems = [{
  label: 'Combined',
  value: 1
}, {
  label: 'Split 2',
  value: 2
}, {
  label: 'Split 3',
  value: 3
}]

const chartSplitTwoItems = [{
  label: 'Single + pair',
  value: 'single-combined'
}, {
  label: 'Two singles',
  value: 'single-single'
}]

const chartSplitThreeItems = [{
  label: '1 large + 2 small',
  value: 'large-small'
}, {
  label: '3 large',
  value: 'stacked'
}]

const chartSeriesItems = [{
  label: 'Battery',
  value: 'battery'
}, {
  label: 'Load',
  value: 'load'
}, {
  label: 'Runtime',
  value: 'runtime'
}]

const chartWindowSeconds: Record<Exclude<ChartWindow, 'all'>, number> = {
  '15m': 15 * 60,
  '1h': 60 * 60,
  '6h': 6 * 60 * 60,
  '24h': 24 * 60 * 60
}

const filteredHistory = computed<HistoryPoint[]>(() => {
  const points = history.value?.points ?? []
  if (chartWindow.value === 'all' || points.length === 0) {
    return points
  }

  const latestTimestamp = points[points.length - 1]?.timestamp_secs ?? Math.floor(Date.now() / 1000)
  const cutoff = latestTimestamp - chartWindowSeconds[chartWindow.value]
  if (isHistorySortedAscending(points)) {
    const startIdx = lowerBoundByTimestamp(points, cutoff)
    return startIdx === 0 ? points : points.slice(startIdx)
  }
  return points.filter(point => point.timestamp_secs >= cutoff)
})

const chartHistoryDiagnostics = computed(() => {
  const rawPoints = filteredHistory.value
  if (rawPoints.length < 2) {
    return 'Need two samples for chart diagnostics'
  }

  const points = isHistorySortedAscending(rawPoints)
    ? rawPoints
    : [...rawPoints].sort((left, right) => left.timestamp_secs - right.timestamp_secs)
  const pollInterval = Number(config.value?.agent.poll_interval_secs ?? 5)
  const gapThreshold = pollInterval > 0 ? pollInterval * 3 : 0
  let gapCount = 0
  let maxGap = 0
  const batteryValues = new Set<number>()
  const loadValues = new Set<number>()
  const runtimeValues = new Set<number>()

  for (let i = 0; i < points.length; i += 1) {
    const point = points[i]!
    if (i > 0) {
      const interval = point.timestamp_secs - points[i - 1]!.timestamp_secs
      if (interval > 0) {
        if (interval > maxGap) {
          maxGap = interval
        }
        if (gapThreshold > 0 && interval > gapThreshold) {
          gapCount += 1
        }
      }
    }
    if (point.battery_capacity_percent != null) {
      batteryValues.add(point.battery_capacity_percent)
    }
    if (point.load_percent != null) {
      loadValues.add(point.load_percent)
    }
    if (point.runtime_remaining_secs != null) {
      runtimeValues.add(point.runtime_remaining_secs)
    }
  }

  const span = points[points.length - 1]!.timestamp_secs - points[0]!.timestamp_secs
  const valueCounts = [
    `Battery ${formatCount(batteryValues.size, 'value')}`,
    `Load ${formatCount(loadValues.size, 'value')}`,
    `Runtime ${formatCount(runtimeValues.size, 'value')}`
  ].join(' · ')

  return [
    `span ${formatCompactDuration(span)}`,
    `max gap ${formatCompactDuration(maxGap)}`,
    `${formatCount(gapCount + 1, 'segment')}`,
    valueCounts
  ].join(' · ')
})

const chartWindowLabel = computed(() => {
  return chartWindowItems.find(item => item.value === chartWindow.value)?.label ?? 'Selected range'
})

const normalizedChartPanelCount = computed(() => Number(chartPanelCount.value) || 1)

const liveStatusMeta = computed(() => {
  switch (liveTransport.value) {
    case 'sse':
      return {
        label: 'Live',
        dotClass: 'bg-success',
        tooltip: 'Streaming live updates (SSE)'
      }
    case 'polling': {
      const intervalSecs = Math.max(5, Number(config.value?.agent.poll_interval_secs ?? 5))
      return {
        label: 'Polling',
        dotClass: 'bg-warning',
        tooltip: `Fallback polling every ${intervalSecs}s`
      }
    }
    case 'paused':
      return {
        label: 'Paused',
        dotClass: 'bg-muted',
        tooltip: 'Live refresh paused'
      }
    default:
      return {
        label: 'Connecting',
        dotClass: 'bg-muted',
        tooltip: 'Establishing live connection'
      }
  }
})

const chartSeriesControlCount = computed(() => {
  if (normalizedChartPanelCount.value === 2 && chartSplitTwoMode.value === 'single-single') {
    return 2
  }

  return 3
})

function setChartSeries(index: number, value: unknown) {
  if (!isChartSeriesKey(value)) {
    return
  }

  const next = [...chartSeriesOrder.value]
  const duplicate = next.indexOf(value)
  if (duplicate !== -1 && duplicate !== index) {
    next[duplicate] = next[index]
  }
  next[index] = value
  chartSeriesOrder.value = next
}

function isChartSeriesKey(value: unknown): value is ChartSeriesKey {
  return value === 'battery' || value === 'load' || value === 'runtime'
}

function formatCompactDuration(seconds: number) {
  if (seconds < 60) {
    return `${seconds}s`
  }
  if (seconds < 3600) {
    return `${Math.floor(seconds / 60)}m ${seconds % 60}s`
  }

  const hours = Math.floor(seconds / 3600)
  const minutes = Math.floor((seconds % 3600) / 60)
  return minutes > 0 ? `${hours}h ${minutes}m` : `${hours}h`
}

function formatCount(value: number, label: string) {
  return `${value} ${label}${value === 1 ? '' : 's'}`
}
</script>

<template>
  <UDashboardPanel id="dashboard">
    <template #header>
      <UDashboardNavbar title="Dashboard" :ui="{ right: 'gap-3' }">
        <template #leading>
          <UDashboardSidebarCollapse />
        </template>

        <template #right>
          <UTooltip text="Notifications" :shortcuts="['N']">
            <UButton
              color="neutral"
              variant="ghost"
              square
              @click="isNotificationsSlideoverOpen = true"
            >
              <UChip color="primary" inset :show="unreadEventCount > 0">
                <UIcon name="i-lucide-bell" class="size-5 shrink-0" />
              </UChip>
            </UButton>
          </UTooltip>

          <UTooltip text="Refresh">
            <UButton
              icon="i-lucide-refresh-cw"
              color="neutral"
              variant="ghost"
              square
              :loading="manualRefreshing"
              @click="refreshAll({ manual: true })"
            />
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
          <div class="flex items-center gap-4">
            <UTooltip :text="liveStatusMeta.tooltip">
              <span class="inline-flex items-center gap-1.5 text-xs font-medium text-muted">
                <span class="size-2 rounded-full" :class="liveStatusMeta.dotClass" />
                <span>{{ liveStatusMeta.label }}</span>
              </span>
            </UTooltip>
            <UCheckbox v-model="autoRefresh" label="Live refresh" />
          </div>
        </template>
      </UDashboardToolbar>
    </template>

    <template #body>
      <div class="space-y-6">
        <div v-if="dashboardBanners.length" class="grid gap-2">
          <UAlert
            v-for="banner in dashboardBanners"
            :key="banner.key"
            :color="banner.tone"
            variant="soft"
            :icon="banner.icon"
            :title="banner.title"
            :description="banner.detail"
            :ui="{
              icon: 'self-center size-5 shrink-0'
            }"
          />
        </div>

        <UAlert
          v-if="actionResult"
          color="success"
          variant="soft"
          icon="i-lucide-circle-check"
          :title="actionResult"
        />

        <UCard>
          <div class="grid gap-6 lg:grid-cols-[minmax(0,1fr)_18rem]">
            <div class="min-w-0">
              <div class="flex items-center gap-3">
                <UBadge
                  :color="dashboardStatus.tone"
                  variant="soft"
                  size="lg"
                  square
                >
                  <UIcon :name="dashboardStatus.icon" class="size-5" />
                </UBadge>
                <UBadge :color="healthTone" variant="subtle">
                  {{ health?.status ?? 'unknown' }}
                </UBadge>
              </div>

              <p class="mt-6 text-sm font-medium text-muted">
                Current state
              </p>
              <h1 class="mt-2 text-3xl font-semibold text-highlighted">
                {{ dashboardStatus.label }}
              </h1>
              <p class="mt-2 text-sm leading-6 text-muted">
                {{ dashboardStatus.detail }}
              </p>
            </div>

            <dl class="grid min-w-0 gap-x-5 gap-y-4 self-start sm:grid-cols-2">
              <div class="sm:col-span-2">
                <dt class="text-sm text-muted">
                  Model
                </dt>
                <dd class="mt-1 break-words font-medium text-highlighted">
                  {{ snapshot?.model ?? '-' }}
                </dd>
              </div>
              <div>
                <dt class="text-sm text-muted">
                  Driver
                </dt>
                <dd class="mt-1 truncate font-medium text-highlighted">
                  {{ snapshotResponse?.driver ?? health?.driver ?? '-' }}
                </dd>
              </div>
              <div>
                <dt class="text-sm text-muted">
                  Poll
                </dt>
                <dd class="mt-1 truncate font-medium text-highlighted">
                  {{ config?.agent.poll_interval_secs ?? '-' }}s
                </dd>
              </div>
            </dl>
          </div>
        </UCard>

        <UPageGrid class="lg:grid-cols-5 gap-4 sm:gap-6 lg:gap-px">
          <UPageCard
            v-for="metric in metricCards"
            :key="metric.label"
            :title="metric.label"
            variant="subtle"
            :ui="{
              container: 'gap-y-1.5',
              wrapper: 'items-start',
              leading: 'p-2.5 rounded-full bg-primary/10 ring ring-inset ring-primary/25',
              title: 'font-normal text-muted text-xs uppercase'
            }"
            class="lg:rounded-none first:rounded-l-lg last:rounded-r-lg hover:z-1"
          >
            <template #leading>
              <UTooltip v-if="metric.action" :text="metric.action.tooltip">
                <button
                  type="button"
                  class="inline-flex size-5 shrink-0 items-center justify-center text-primary disabled:cursor-not-allowed disabled:opacity-50"
                  :disabled="metric.action.disabled"
                  @click.stop="metric.action.onClick"
                >
                  <UIcon :name="metric.icon" class="size-5" />
                </button>
              </UTooltip>
              <UIcon v-else :name="metric.icon" class="size-5 shrink-0 text-primary" />
            </template>

            <div class="flex min-w-0 items-baseline gap-2">
              <span class="min-w-0 break-words text-2xl font-semibold text-highlighted">
                {{ metric.value }}
              </span>
              <span v-if="metric.detail && metric.detail !== '-'" class="text-sm font-medium text-muted">
                {{ metric.detail }}
              </span>
            </div>
          </UPageCard>
        </UPageGrid>

        <div class="grid gap-6 xl:grid-cols-[minmax(0,1fr)_24rem]">
          <div class="space-y-6 min-w-0">
            <UCard :ui="{ body: 'px-0! pt-0! pb-3!' }">
              <template #header>
                <div class="flex flex-wrap items-start justify-between gap-4">
                  <div>
                    <p class="font-semibold text-highlighted">
                      Telemetry history
                    </p>
                    <p class="mt-1 text-sm text-muted">
                      {{ filteredHistory.length }} shown · {{ chartWindowLabel }}
                    </p>
                    <p v-if="filteredHistory.length > 1" class="mt-1 text-xs text-muted">
                      {{ chartHistoryDiagnostics }}
                    </p>
                  </div>
                  <div class="flex flex-wrap items-center gap-2">
                    <USelect
                      v-model="chartWindow"
                      :items="chartWindowItems"
                      class="w-40"
                    />
                    <USelect
                      v-model="chartPanelCount"
                      :items="chartPanelItems"
                      class="w-32"
                    />
                    <USelect
                      v-if="normalizedChartPanelCount === 2"
                      v-model="chartSplitTwoMode"
                      :items="chartSplitTwoItems"
                      class="w-40"
                    />
                    <USelect
                      v-if="normalizedChartPanelCount === 3"
                      v-model="chartSplitThreeLayout"
                      :items="chartSplitThreeItems"
                      class="w-44"
                    />
                    <template v-for="index in chartSeriesControlCount" :key="index">
                      <USelect
                        :model-value="chartSeriesOrder[index - 1]"
                        :items="chartSeriesItems"
                        class="w-32"
                        @update:model-value="setChartSeries(index - 1, $event)"
                      />
                    </template>
                  </div>
                </div>
              </template>

              <HomeChart
                v-if="filteredHistory.length > 1"
                :history="filteredHistory"
                :panel-count="normalizedChartPanelCount"
                :split-two-mode="chartSplitTwoMode"
                :split-three-layout="chartSplitThreeLayout"
                :series-order="chartSeriesOrder"
                :sample-interval-secs="config?.agent.poll_interval_secs ?? 5"
              />
              <div v-else class="h-96 grid place-items-center text-sm text-muted">
                Waiting for history samples.
              </div>
            </UCard>

            <UCard>
              <template #header>
                <div class="flex items-center justify-between gap-3">
                  <div>
                    <p class="text-xs text-muted uppercase mb-1.5">
                      PowerChute capability
                    </p>
                    <p class="text-2xl text-highlighted font-semibold">
                      {{ settingsStats.available }}/{{ settingsStats.total }}
                    </p>
                  </div>
                  <UButton
                    icon="i-lucide-arrow-right"
                    color="neutral"
                    variant="ghost"
                    square
                    to="/settings"
                  />
                </div>
              </template>

              <UTable
                :data="powerSettings"
                :columns="[{
                  accessorKey: 'name',
                  header: 'Setting'
                }, {
                  accessorKey: 'target',
                  header: 'Target'
                }]"
                class="shrink-0"
              >
                <template #name-cell="{ row }">
                  <button class="text-left font-medium text-highlighted" @click="selectSetting(row.original)">
                    {{ row.original.name }}
                  </button>
                </template>
                <template #target-cell="{ row }">
                  <span class="text-muted">{{ settingValue(row.original) }}</span>
                </template>
              </UTable>
            </UCard>
          </div>

          <div class="space-y-6 min-w-0">
            <UCard>
              <template #header>
                <p class="font-semibold text-highlighted">
                  Protection policy
                </p>
              </template>

              <div class="space-y-4">
                <div
                  v-for="card in protectionCards"
                  :key="card.label"
                  class="flex items-center justify-between gap-3"
                >
                  <div class="flex min-w-0 items-center gap-3">
                    <UIcon :name="card.icon" class="size-5 text-muted" />
                    <div class="min-w-0">
                      <p class="truncate text-sm font-medium text-highlighted">
                        {{ card.label }}
                      </p>
                      <p class="text-sm text-muted">
                        {{ card.current }}
                      </p>
                    </div>
                  </div>
                  <UBadge :color="card.tone" variant="soft">
                    {{ card.value }}
                  </UBadge>
                </div>
              </div>
            </UCard>

            <UCard>
              <template #header>
                <p class="font-semibold text-highlighted">
                  UPS identity
                </p>
              </template>

              <dl class="space-y-3 text-sm">
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">
                    Serial
                  </dt>
                  <dd class="truncate text-highlighted">
                    {{ snapshot?.serial ?? '-' }}
                  </dd>
                </div>
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">
                    Raw status
                  </dt>
                  <dd class="truncate text-highlighted">
                    {{ snapshot?.raw_status ?? '-' }}
                  </dd>
                </div>
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">
                    USB device
                  </dt>
                  <dd class="truncate text-highlighted">
                    {{ config?.ups.usb_device ?? '-' }}
                  </dd>
                </div>
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">
                    Serial port
                  </dt>
                  <dd class="truncate text-highlighted">
                    {{ config?.ups.serial_port ?? '-' }}
                  </dd>
                </div>
              </dl>
            </UCard>

            <UCard>
              <template #header>
                <p class="font-semibold text-highlighted">
                  API policy
                </p>
              </template>

              <dl class="space-y-3 text-sm">
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">
                    Bind
                  </dt>
                  <dd class="truncate text-highlighted">
                    {{ config?.web.bind ?? '-' }}
                  </dd>
                </div>
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">
                    Token
                  </dt>
                  <dd class="text-highlighted">
                    {{ config?.web.token_configured ? 'configured' : 'missing' }}
                  </dd>
                </div>
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">
                    Writes
                  </dt>
                  <dd class="text-highlighted">
                    {{ config?.web.allow_writes ? 'enabled' : 'disabled' }}
                  </dd>
                </div>
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">
                    Output shutdown
                  </dt>
                  <dd class="text-highlighted">
                    {{ config?.web.allow_power_off ? 'enabled' : 'disabled' }}
                  </dd>
                </div>
              </dl>
            </UCard>
          </div>
        </div>
      </div>
    </template>
  </UDashboardPanel>
</template>
