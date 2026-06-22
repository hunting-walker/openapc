<script setup lang="ts">
import { computed, useTemplateRef } from 'vue'
import { format } from 'date-fns'
import { VisXYContainer, VisLine, VisAxis, VisArea, VisCrosshair, VisTooltip } from '@unovis/vue'
import { useElementSize } from '@vueuse/core'
import type { HistoryPoint } from '../../types/openapc'

const cardRef = useTemplateRef<HTMLElement | null>('cardRef')

const props = defineProps<{
  history: HistoryPoint[]
}>()

type DataRecord = {
  date: Date
  battery: number | null
  load: number | null
  runtime: number | null
}

const { width } = useElementSize(cardRef)

const data = computed<DataRecord[]>(() => props.history.map(point => ({
  date: new Date(point.timestamp_secs * 1000),
  battery: point.battery_capacity_percent,
  load: point.load_percent,
  runtime: point.runtime_remaining_secs == null ? null : Math.round(point.runtime_remaining_secs / 60)
})))

const x = (_: DataRecord, i: number) => i
const battery = (d: DataRecord) => d.battery ?? undefined
const load = (d: DataRecord) => d.load ?? undefined
const runtime = (d: DataRecord) => d.runtime ?? undefined

const latest = computed(() => data.value[data.value.length - 1])

const xTicks = (i: number) => {
  if (i === 0 || i === data.value.length - 1 || !data.value[i]) {
    return ''
  }

  return format(data.value[i].date, 'HH:mm')
}

const template = (d: DataRecord) => [
  format(d.date, 'HH:mm:ss'),
  `Battery: ${d.battery ?? '-'}%`,
  `Load: ${d.load ?? '-'}%`,
  `Runtime: ${d.runtime ?? '-'}m`
].join(' · ')
</script>

<template>
  <div ref="cardRef">
    <div class="px-6 pb-4 flex flex-wrap gap-2">
      <UBadge color="success" variant="subtle">
        Battery {{ latest?.battery ?? '-' }}%
      </UBadge>
      <UBadge color="primary" variant="subtle">
        Load {{ latest?.load ?? '-' }}%
      </UBadge>
      <UBadge color="neutral" variant="subtle">
        Runtime {{ latest?.runtime ?? '-' }}m
      </UBadge>
    </div>

    <VisXYContainer
      :data="data"
      :padding="{ top: 40 }"
      class="h-96"
      :width="width"
    >
      <VisLine :x="x" :y="battery" color="var(--ui-success)" />
      <VisArea :x="x" :y="battery" color="var(--ui-success)" :opacity="0.08" />
      <VisLine :x="x" :y="load" color="var(--ui-primary)" />
      <VisLine :x="x" :y="runtime" color="var(--ui-text-muted)" />

      <VisAxis type="x" :x="x" :tick-format="xTicks" />

      <VisCrosshair color="var(--ui-primary)" :template="template" />

      <VisTooltip />
    </VisXYContainer>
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
