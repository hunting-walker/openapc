<script setup lang="ts">
import { computed, useTemplateRef } from 'vue'
import { VisXYContainer, VisLine, VisAxis, VisArea, VisCrosshair, VisTooltip } from '@unovis/vue'
import { useElementSize } from '@vueuse/core'
import type { HistoryPoint } from '../../types/openapc'
import {
  downsampleChartRecords,
  formatTimeHM,
  formatTimeHMS,
  isHistorySortedAscending,
  type ChartDataRecord
} from '../../utils/chart'

type ChartSeriesKey = 'battery' | 'load' | 'runtime'
type ChartSplitTwoMode = 'single-combined' | 'single-single'
type ChartSplitThreeLayout = 'large-small' | 'stacked'

interface SeriesMeta {
  key: ChartSeriesKey
  label: string
  unit: string
  color: string
}

const cardRef = useTemplateRef<HTMLElement | null>('cardRef')

const props = withDefaults(defineProps<{
  history: HistoryPoint[]
  panelCount?: number
  splitTwoMode?: ChartSplitTwoMode
  splitThreeLayout?: ChartSplitThreeLayout
  seriesOrder?: ChartSeriesKey[]
  sampleIntervalSecs?: number
}>(), {
  panelCount: 1,
  splitTwoMode: 'single-combined',
  splitThreeLayout: 'large-small',
  seriesOrder: () => ['battery', 'load', 'runtime'],
  sampleIntervalSecs: 5
})

const { width } = useElementSize(cardRef)

const seriesMeta: Record<ChartSeriesKey, SeriesMeta> = {
  battery: {
    key: 'battery',
    label: 'Battery',
    unit: '%',
    color: 'var(--ui-success)'
  },
  load: {
    key: 'load',
    label: 'Load',
    unit: '%',
    color: 'var(--ui-warning)'
  },
  runtime: {
    key: 'runtime',
    label: 'Runtime',
    unit: 'm',
    color: 'var(--ui-info)'
  }
}

const sortedHistory = computed(() => {
  return isHistorySortedAscending(props.history)
    ? props.history
    : [...props.history].sort((left, right) => left.timestamp_secs - right.timestamp_secs)
})

const medianSampleInterval = computed(() => {
  const points = sortedHistory.value
  const intervals: number[] = []
  for (let i = 1; i < points.length; i += 1) {
    const interval = points[i]!.timestamp_secs - points[i - 1]!.timestamp_secs
    if (interval > 0) {
      intervals.push(interval)
    }
  }
  if (intervals.length === 0) {
    return 0
  }

  intervals.sort((left, right) => left - right)
  return intervals[Math.floor(intervals.length / 2)]!
})

const sampleInterval = computed(() => {
  return Number(props.sampleIntervalSecs) > 0
    ? Number(props.sampleIntervalSecs)
    : medianSampleInterval.value
})

const gapThreshold = computed(() => {
  return sampleInterval.value > 0 ? sampleInterval.value * 3 : 0
})

const rawData = computed<ChartDataRecord[]>(() => {
  return sortedHistory.value.map(point => ({
    date: new Date(point.timestamp_secs * 1000),
    timestamp: point.timestamp_secs,
    battery: point.battery_capacity_percent,
    load: point.load_percent,
    runtime: point.runtime_remaining_secs == null ? null : Math.round(point.runtime_remaining_secs / 60),
    gap: false
  }))
})

const hasTelemetryGaps = computed(() => {
  const records = rawData.value
  const threshold = gapThreshold.value
  if (records.length < 2 || threshold <= 0) {
    return false
  }

  for (let i = 1; i < records.length; i += 1) {
    if (records[i]!.timestamp - records[i - 1]!.timestamp > threshold) {
      return true
    }
  }
  return false
})

const maxRenderedPoints = computed(() => {
  const effectiveWidth = width.value > 0 ? width.value : 640
  const perChartWidth = normalizedPanelCount.value >= 2 ? effectiveWidth / 2 : effectiveWidth
  return Math.max(240, Math.min(720, Math.ceil(perChartWidth / 160) * 120))
})

const data = computed<ChartDataRecord[]>(() => {
  return downsampleChartRecords(rawData.value, gapThreshold.value, maxRenderedPoints.value)
})

const visibleSeries = computed(() => {
  return props.seriesOrder.map(key => seriesMeta[key])
})

const normalizedPanelCount = computed(() => {
  return Math.min(Math.max(Number(props.panelCount) || 1, 1), 3)
})

const chartGroups = computed(() => {
  const series = visibleSeries.value
  const count = normalizedPanelCount.value
  if (count === 1) {
    return [series]
  }
  if (count === 2) {
    return props.splitTwoMode === 'single-single'
      ? [[series[0]], [series[1]]]
      : [[series[0]], series.slice(1)]
  }
  return series.map(item => [item])
})

const gridClass = computed(() => {
  const count = normalizedPanelCount.value
  if (count === 1 || (count === 3 && props.splitThreeLayout === 'stacked')) {
    return 'grid-cols-1'
  }
  if (count === 2) {
    return 'lg:grid-cols-2'
  }
  return 'lg:grid-cols-2'
})

const chartClass = (index: number) => {
  if (normalizedPanelCount.value === 3 && props.splitThreeLayout === 'large-small' && index === 0) {
    return 'h-96 lg:col-span-2'
  }
  return 'h-96'
}

const latest = computed(() => rawData.value[rawData.value.length - 1])

const x = (d: ChartDataRecord) => d.timestamp

const xTicks = (value: number) => {
  if (!Number.isFinite(value)) {
    return ''
  }

  return formatTimeHM(new Date(value * 1000))
}

const seriesAccessors: Record<ChartSeriesKey, (d: ChartDataRecord) => number | undefined> = {
  battery: d => (d.gap ? undefined : d.battery ?? undefined),
  load: d => (d.gap ? undefined : d.load ?? undefined),
  runtime: d => (d.gap ? undefined : d.runtime ?? undefined)
}

const areaAvailability = computed<Record<ChartSeriesKey, boolean>>(() => {
  if (hasTelemetryGaps.value) {
    return { battery: false, load: false, runtime: false }
  }
  let battery = true
  let load = true
  let runtime = true
  for (const record of rawData.value) {
    if (record.battery == null) {
      battery = false
    }
    if (record.load == null) {
      load = false
    }
    if (record.runtime == null) {
      runtime = false
    }
    if (!battery && !load && !runtime) {
      break
    }
  }
  return { battery, load, runtime }
})

const latestValue = (series: SeriesMeta) => {
  const value = latest.value?.[series.key]
  return value == null ? '-' : `${value}${series.unit}`
}

const tooltipFor = (seriesList: SeriesMeta[]) => {
  return (d: ChartDataRecord) => [
    formatTimeHMS(d.date),
    ...seriesList.map((series) => {
      const value = d[series.key]
      return `${series.label}: ${value == null ? '-' : `${value}${series.unit}`}`
    })
  ].join(' · ')
}

const chartGroupConfigs = computed(() => {
  return chartGroups.value.map(seriesList => ({
    key: seriesList.map(series => series.key).join('-'),
    seriesList,
    tooltip: tooltipFor(seriesList)
  }))
})
</script>

<template>
  <div ref="cardRef">
    <div class="px-6 pb-4 flex flex-wrap gap-2">
      <UBadge
        v-for="series in visibleSeries"
        :key="series.key"
        color="neutral"
        variant="subtle"
      >
        {{ series.label }} {{ latestValue(series) }}
      </UBadge>
    </div>

    <div
      class="grid gap-3 px-2"
      :class="gridClass"
    >
      <VisXYContainer
        v-for="(group, index) in chartGroupConfigs"
        :key="group.key"
        :data="data"
        :padding="{ top: 32, left: 44, right: 20, bottom: 28 }"
        :class="chartClass(index)"
        :width="normalizedPanelCount === 1 ? width : undefined"
      >
        <template v-for="series in group.seriesList" :key="series.key">
          <VisLine
            :x="x"
            :y="seriesAccessors[series.key]"
            :color="series.color"
          />
          <VisArea
            v-if="group.seriesList.length === 1 && areaAvailability[series.key]"
            :x="x"
            :y="seriesAccessors[series.key]"
            :color="series.color"
            :opacity="0.08"
          />
        </template>

        <VisAxis type="x" :x="x" :tick-format="xTicks" />
        <VisAxis type="y" />

        <VisCrosshair color="var(--ui-primary)" :template="group.tooltip" />

        <VisTooltip />
      </VisXYContainer>
    </div>
  </div>
</template>

<style scoped>
.unovis-xy-container {
  --vis-crosshair-line-stroke-color: var(--ui-primary);
  --vis-crosshair-circle-stroke-color: var(--ui-bg);

  --vis-axis-grid-color: var(--ui-border);
  --vis-axis-tick-color: var(--ui-border);
  --vis-axis-tick-label-color: var(--ui-text-dimmed);

  --vis-tooltip-background-color: var(--ui-bg);
  --vis-tooltip-border-color: var(--ui-border);
  --vis-tooltip-text-color: var(--ui-text-highlighted);
}
</style>
