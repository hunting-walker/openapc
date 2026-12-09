import type { EventResponse, LineState, UpsSnapshot } from '../types/openapc'

export type EventKindFilter = 'all' | 'power' | 'battery' | 'runtime' | 'load' | 'shutdown' | 'communication' | 'info'

export function errorMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

export function normalizeLineState(value: string | undefined): LineState {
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

export function lineStateFromRawStatus(value: string | null | undefined): LineState {
  const status = value?.toLowerCase() ?? ''
  if (/\bdischarging=1\b/.test(status) || /\bac_present=0\b/.test(status)) {
    return 'on_battery'
  }
  if (/\bac_present=1\b/.test(status) || /\bdischarging=0\b/.test(status)) {
    return 'online'
  }
  return 'unknown'
}

export function lineStateLabel(value: UpsSnapshot['line_state'] | undefined): string {
  switch (normalizeLineState(value)) {
    case 'online':
      return 'Online'
    case 'on_battery':
      return 'On battery'
    case 'unknown':
      return 'Unknown'
  }
}

export function lineStateTone(
  value: UpsSnapshot['line_state'] | undefined
): 'success' | 'warning' | 'error' {
  const state = normalizeLineState(value)
  if (state === 'online') {
    return 'success'
  }
  if (state === 'on_battery') {
    return 'warning'
  }
  return 'error'
}

export function eventKindLabel(value: string): string {
  return value
    .split('_')
    .map(part => part.charAt(0).toUpperCase() + part.slice(1))
    .join(' ')
}

export function eventIcon(event: EventResponse): string {
  const icons: Record<string, string> = {
    online: 'i-lucide-plug',
    on_battery: 'i-lucide-battery-warning',
    low_battery: 'i-lucide-battery-low',
    runtime_low: 'i-lucide-clock-alert',
    output_load_high: 'i-lucide-gauge',
    communication_lost: 'i-lucide-wifi-off',
    device_conflict: 'i-lucide-triangle-alert',
    shutdown_scheduled: 'i-lucide-calendar-clock',
    shutdown_started: 'i-lucide-power',
    runtime_calibration_started: 'i-lucide-battery-charging',
    runtime_calibration_finished: 'i-lucide-circle-check',
    runtime_calibration_aborted: 'i-lucide-ban',
    runtime_calibration_failed: 'i-lucide-circle-alert'
  }
  return icons[event.kind] ?? 'i-lucide-info'
}

export function eventKindMatchesFilter(event: EventResponse, filter: EventKindFilter): boolean {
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
      return event.kind === 'communication_lost' || event.kind === 'device_conflict'
    case 'info':
      return event.kind === 'info'
    default:
      return true
  }
}

export function eventBorderClass(event: EventResponse): string {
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

export function formatPercent(value: number | null | undefined): string {
  return value == null ? '-' : `${value}%`
}

export function formatVoltage(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) {
    return '-'
  }
  const formatted = value.toLocaleString(undefined, {
    maximumFractionDigits: value < 100 ? 1 : 0
  })
  return `${formatted} V`
}

export function formatEnergyKwh(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) {
    return '-'
  }
  return `${value.toLocaleString(undefined, {
    minimumFractionDigits: value < 10 ? 2 : 1,
    maximumFractionDigits: value < 10 ? 2 : 1
  })} kWh`
}

export function formatDuration(value: number | null | undefined): string {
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

export function formatTime(value: number | null | undefined): string {
  return value == null ? '-' : new Date(value * 1000).toLocaleString()
}

export function parseOptionalInt(
  raw: string | number | null | undefined,
  label: string,
  min: number,
  max?: number
): number | null {
  const trimmed = String(raw ?? '').trim()
  if (!trimmed) {
    return null
  }
  const value = Number(trimmed)
  if (!Number.isInteger(value) || value < min || (max !== undefined && value > max)) {
    throw new Error(
      max !== undefined
        ? `${label} must be an integer between ${min} and ${max}.`
        : `${label} must be an integer >= ${min}.`
    )
  }
  return value
}
