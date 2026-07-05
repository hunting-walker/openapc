<script setup lang="ts">
import { computed, useTemplateRef } from 'vue'
import { format } from 'date-fns'
import { VisXYContainer, VisLine, VisAxis, VisArea, VisCrosshair, VisTooltip } from '@unovis/vue'
import { useElementSize } from '@vueuse/core'
import type { HistoryPoint } from '../../types/openapc'

type ChartSeriesKey = 'battery' | 'load' | 'runtime'
type ChartSplitTwoMode = 'single-combined' | 'single-single'
type ChartSplitThreeLayout = 'large-small' | 'stacked'

interface SeriesMeta {
  key: ChartSeriesKey
  label: string
  unit: string
  color: string
}

type DataRecord = {
  date: Date
  timestamp: number
  battery: number | null
  load: number | null
  runtime: number | null
  gap: boolean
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
  return [...props.history].sort((left, right) => left.timestamp_secs - right.timestamp_secs)
})

const medianSampleInterval = computed(() => {
  const intervals = sortedHistory.value
    .slice(1)
    .map((point, index) => point.timestamp_secs - sortedHistory.value[index].timestamp_secs)
    .filter(interval => interval > 0)
    .sort((left, right) => left - right)

  if (intervals.length === 0) {
    return 0
  }

  return intervals[Math.floor(intervals.length / 2)]
})

const sampleInterval = computed(() => {
  return Number(props.sampleIntervalSecs) > 0
    ? Number(props.sampleIntervalSecs)
    : medianSampleInterval.value
})

const gapThreshold = computed(() => {
  return sampleInterval.value > 0 ? sampleInterval.value * 3 : 0
})

const rawData = computed<DataRecord[]>(() => {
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

  return records.some((record, index) => {
    return index > 0 && record.timestamp - records[index - 1].timestamp > threshold
  })
})

const data = computed<DataRecord[]>(() => {
  const records = rawData.value
  const threshold = gapThreshold.value
  if (records.length < 2 || threshold <= 0) {
    return records
  }

  const points: DataRecord[] = []
  for (const record of records) {
    const previous = points[points.length - 1]
    if (previous && record.timestamp - previous.timestamp > threshold) {
      const gapTimestamp = Math.floor((previous.timestamp + record.timestamp) / 2)
      points.push({
        date: new Date(gapTimestamp * 1000),
        timestamp: gapTimestamp,
        battery: null,
        load: null,
        runtime: null,
        gap: true
      })
    }

    points.push(record)
  }

  return points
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

const x = (d: DataRecord) => d.timestamp

const xTicks = (value: number) => {
  if (!Number.isFinite(value)) {
    return ''
  }

  return format(new Date(value * 1000), 'HH:mm')
}

const valueAccessor = (series: SeriesMeta) => {
  return (d: DataRecord) => d.gap ? undefined : d[series.key] ?? undefined
}

const canRenderArea = (series: SeriesMeta) => {
  return !hasTelemetryGaps.value && rawData.value.every(record => record[series.key] != null)
}

const latestValue = (series: SeriesMeta) => {
  const value = latest.value?.[series.key]
  return value == null ? '-' : `${value}${series.unit}`
}

const tooltipFor = (seriesList: SeriesMeta[]) => {
  return (d: DataRecord) => [
    format(d.date, 'HH:mm:ss'),
    ...seriesList.map(series => {
      const value = d[series.key]
      return `${series.label}: ${value == null ? '-' : `${value}${series.unit}`}`
    })
  ].join(' · ')
}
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
        v-for="(seriesList, index) in chartGroups"
        :key="seriesList.map(series => series.key).join('-')"
        :data="data"
        :padding="{ top: 32, left: 44, right: 20, bottom: 28 }"
        :class="chartClass(index)"
        :width="normalizedPanelCount === 1 ? width : undefined"
      >
        <template v-for="series in seriesList" :key="series.key">
          <VisLine
            :x="x"
            :y="valueAccessor(series)"
            :color="series.color"
          />
          <VisArea
            v-if="seriesList.length === 1 && canRenderArea(series)"
            :x="x"
            :y="valueAccessor(series)"
            :color="series.color"
            :opacity="0.08"
          />
        </template>

        <VisAxis type="x" :x="x" :tick-format="xTicks" />
        <VisAxis type="y" />

        <VisCrosshair color="var(--ui-primary)" :template="tooltipFor(seriesList)" />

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
