<script setup lang="ts">
import { computed } from 'vue'
import { Line } from 'vue-chartjs'
import {
  Chart as ChartJS,
  CategoryScale,
  LinearScale,
  PointElement,
  LineElement,
  Title,
  Tooltip,
  Legend,
  Filler
} from 'chart.js'
import type { ChartOptions } from 'chart.js'
import type { HistoryPoint } from '../types'

ChartJS.register(
  CategoryScale,
  LinearScale,
  PointElement,
  LineElement,
  Title,
  Tooltip,
  Legend,
  Filler
)

interface Props {
  history: HistoryPoint[]
  metric: 'battery' | 'load' | 'runtime'
}

const props = defineProps<Props>()

const chartData = computed(() => {
  const points = props.history
  const labels = points.map((p) => {
    const date = new Date(p.timestamp_secs * 1000)
    return date.toLocaleTimeString('en-US', { hour: '2-digit', minute: '2-digit' })
  })

  let data: (number | null)[] = []
  let label = ''
  let color = ''

  if (props.metric === 'battery') {
    data = points.map((p) => p.battery_capacity_percent)
    label = 'Battery (%)'
    color = 'rgb(16, 185, 129)' // emerald-500
  } else if (props.metric === 'load') {
    data = points.map((p) => p.load_percent)
    label = 'Load (%)'
    color = 'rgb(59, 130, 246)' // blue-500
  } else {
    data = points.map((p) =>
      p.runtime_remaining_secs == null ? null : p.runtime_remaining_secs / 60
    )
    label = 'Runtime (min)'
    color = 'rgb(139, 92, 246)' // violet-500
  }

  return {
    labels,
    datasets: [
      {
        label,
        data,
        borderColor: color,
        backgroundColor: color.replace('rgb', 'rgba').replace(')', ', 0.1)'),
        borderWidth: 2,
        pointRadius: 0,
        pointHoverRadius: 4,
        fill: true,
        tension: 0.3
      }
    ]
  }
})

const chartOptions = computed<ChartOptions<'line'>>(() => ({
  responsive: true,
  maintainAspectRatio: false,
  interaction: {
    mode: 'index',
    intersect: false
  },
  plugins: {
    legend: {
      display: false
    },
    tooltip: {
      backgroundColor: 'rgba(0, 0, 0, 0.8)',
      padding: 8,
      displayColors: false
    }
  },
  scales: {
    x: {
      grid: {
        display: false
      },
      ticks: {
        maxTicksLimit: 6,
        color: 'rgb(120, 113, 108)' // stone-500
      }
    },
    y: {
      beginAtZero: true,
      max: props.metric === 'runtime' ? undefined : 100,
      grid: {
        color: 'rgba(120, 113, 108, 0.1)'
      },
      ticks: {
        color: 'rgb(120, 113, 108)'
      }
    }
  }
}))
</script>

<template>
  <div class="chart-container">
    <Line :data="chartData" :options="chartOptions" />
  </div>
</template>

<style scoped>
.chart-container {
  position: relative;
  height: 180px;
  width: 100%;
}
</style>
