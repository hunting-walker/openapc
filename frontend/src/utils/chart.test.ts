import { describe, expect, it } from 'vitest'

import {
  downsampleChartRecords,
  formatTimeHM,
  formatTimeHMS,
  isHistorySortedAscending,
  lowerBoundByTimestamp,
  type ChartDataRecord
} from './chart'

describe('chart utils', () => {
  it('formats 24-hour local HH:mm and HH:mm:ss timestamps', () => {
    const date = new Date(2026, 5, 1, 9, 4, 7)
    expect(formatTimeHM(date)).toBe('09:04')
    expect(formatTimeHMS(date)).toBe('09:04:07')
  })

  it('checks ascending order and computes lower-bound index', () => {
    const sorted = [10, 20, 30, 40].map(ts => ({
      timestamp_secs: ts,
      battery_capacity_percent: 100,
      runtime_remaining_secs: 3600,
      load_percent: 10,
      line_state: 'online' as const
    }))
    expect(isHistorySortedAscending(sorted)).toBe(true)
    expect(lowerBoundByTimestamp(sorted, 5)).toBe(0)
    expect(lowerBoundByTimestamp(sorted, 20)).toBe(1)
    expect(lowerBoundByTimestamp(sorted, 25)).toBe(2)
    expect(lowerBoundByTimestamp(sorted, 45)).toBe(4)

    const unsorted = [sorted[2]!, sorted[0]!, sorted[1]!]
    expect(isHistorySortedAscending(unsorted)).toBe(false)
  })

  it('keeps small series intact while still inserting gap markers', () => {
    const records: ChartDataRecord[] = [
      record(100, 100, 10, 60),
      record(105, 99, 12, 58),
      record(200, 95, 25, 45),
      record(205, 96, 20, 48)
    ]

    const result = downsampleChartRecords(records, 15, 300)
    expect(result.map(item => item.gap)).toEqual([false, false, true, false, false])
    expect(result[2]!.timestamp).toBe(152)
    expect(result[2]!.battery).toBeNull()
  })

  it('downsamples 20,000 records to bounded size while preserving peaks, dips, endpoints, and gaps', () => {
    const records: ChartDataRecord[] = []
    for (let i = 0; i < 10_000; i += 1) {
      records.push(record(1000 + i * 5, 100, 15, 60))
    }
    records[3456] = record(1000 + 3456 * 5, 42, 15, 60)
    records[6789] = record(1000 + 6789 * 5, 100, 94, 60)
    const gapStart = 1000 + 10_000 * 5 + 300
    for (let i = 0; i < 10_000; i += 1) {
      records.push(record(gapStart + i * 5, 98, 18, 55))
    }
    records[14_321] = record(gapStart + 4321 * 5, 98, 18, 9)

    const result = downsampleChartRecords(records, 15, 300)
    expect(result.length).toBeLessThanOrEqual(305)
    expect(result.filter(item => item.gap)).toHaveLength(1)
    expect(result[0]!.timestamp).toBe(records[0]!.timestamp)
    expect(result[result.length - 1]!.timestamp).toBe(records[records.length - 1]!.timestamp)
    expect(result.some(item => item.battery === 42)).toBe(true)
    expect(result.some(item => item.load === 94)).toBe(true)
    expect(result.some(item => item.runtime === 9)).toBe(true)
  })
})

function record(
  timestamp: number,
  battery: number | null,
  load: number | null,
  runtime: number | null
): ChartDataRecord {
  return {
    date: new Date(timestamp * 1000),
    timestamp,
    battery,
    load,
    runtime,
    gap: false
  }
}
