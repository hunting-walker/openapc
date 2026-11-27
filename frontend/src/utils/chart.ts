import type { HistoryPoint } from '../types/openapc'

export interface ChartDataRecord {
  date: Date
  timestamp: number
  battery: number | null
  load: number | null
  runtime: number | null
  gap: boolean
}

function pad2(value: number): string {
  return value < 10 ? `0${value}` : `${value}`
}

export function formatTimeHM(date: Date): string {
  return `${pad2(date.getHours())}:${pad2(date.getMinutes())}`
}

export function formatTimeHMS(date: Date): string {
  return `${pad2(date.getHours())}:${pad2(date.getMinutes())}:${pad2(date.getSeconds())}`
}

export function isHistorySortedAscending(points: readonly HistoryPoint[]): boolean {
  for (let i = 1; i < points.length; i += 1) {
    if (points[i]!.timestamp_secs < points[i - 1]!.timestamp_secs) {
      return false
    }
  }
  return true
}

export function lowerBoundByTimestamp(
  points: readonly HistoryPoint[],
  targetTimestamp: number
): number {
  let low = 0
  let high = points.length
  while (low < high) {
    const mid = (low + high) >>> 1
    if (points[mid]!.timestamp_secs < targetTimestamp) {
      low = mid + 1
    } else {
      high = mid
    }
  }
  return low
}

function createGapRecord(previous: ChartDataRecord, next: ChartDataRecord): ChartDataRecord {
  const gapTimestamp = Math.floor((previous.timestamp + next.timestamp) / 2)
  return {
    date: new Date(gapTimestamp * 1000),
    timestamp: gapTimestamp,
    battery: null,
    load: null,
    runtime: null,
    gap: true
  }
}

function splitSegments(
  records: readonly ChartDataRecord[],
  gapThreshold: number
): Array<{ start: number, end: number }> {
  const segments: Array<{ start: number, end: number }> = []
  let start = 0
  for (let i = 1; i < records.length; i += 1) {
    if (gapThreshold > 0 && records[i]!.timestamp - records[i - 1]!.timestamp > gapThreshold) {
      segments.push({ start, end: i })
      start = i
    }
  }
  segments.push({ start, end: records.length })
  return segments
}

function downsampleSegment(
  records: readonly ChartDataRecord[],
  start: number,
  end: number,
  budget: number,
  out: ChartDataRecord[]
) {
  const length = end - start
  if (length <= budget || length <= 2 || budget <= 2) {
    if (length <= budget || length <= 2) {
      for (let i = start; i < end; i += 1) {
        out.push(records[i]!)
      }
      return
    }
    out.push(records[start]!)
    out.push(records[end - 1]!)
    return
  }

  out.push(records[start]!)

  const interiorStart = start + 1
  const interiorEnd = end - 1
  const interiorLen = interiorEnd - interiorStart
  const interiorBudget = budget - 2
  const bucketCount = Math.max(1, Math.min(interiorLen, Math.floor(interiorBudget / 6) || 1))
  const seriesKeys = ['battery', 'load', 'runtime'] as const

  for (let bucket = 0; bucket < bucketCount; bucket += 1) {
    const bStart = interiorStart + Math.floor((bucket * interiorLen) / bucketCount)
    const bEnd = bucket === bucketCount - 1
      ? interiorEnd
      : interiorStart + Math.floor(((bucket + 1) * interiorLen) / bucketCount)
    if (bStart >= bEnd) {
      continue
    }

    const picked = new Set<number>()
    for (const key of seriesKeys) {
      let minIdx = -1
      let maxIdx = -1
      let minVal = Infinity
      let maxVal = -Infinity
      for (let idx = bStart; idx < bEnd; idx += 1) {
        const val = records[idx]![key]
        if (val == null) {
          continue
        }
        if (val < minVal) {
          minVal = val
          minIdx = idx
        }
        if (val > maxVal) {
          maxVal = val
          maxIdx = idx
        }
      }
      if (minIdx !== -1) {
        picked.add(minIdx)
        picked.add(maxIdx)
      }
    }

    if (picked.size === 0) {
      picked.add(bStart)
    }

    const sortedIndices = Array.from(picked).sort((left, right) => left - right)
    if (bucketCount === 1 && sortedIndices.length > interiorBudget) {
      for (let i = 0; i < interiorBudget; i += 1) {
        out.push(records[sortedIndices[i]!]!)
      }
    } else {
      for (const idx of sortedIndices) {
        out.push(records[idx]!)
      }
    }
  }

  out.push(records[end - 1]!)
}

export function downsampleChartRecords(
  records: readonly ChartDataRecord[],
  gapThreshold: number,
  maxPoints: number
): ChartDataRecord[] {
  if (records.length === 0) {
    return []
  }

  const segments = splitSegments(records, gapThreshold)
  if (records.length <= maxPoints || maxPoints < 4) {
    if (segments.length === 1) {
      return records as ChartDataRecord[]
    }
    const result: ChartDataRecord[] = []
    for (let s = 0; s < segments.length; s += 1) {
      const segment = segments[s]!
      if (s > 0) {
        result.push(createGapRecord(records[segments[s - 1]!.end - 1]!, records[segment.start]!))
      }
      for (let i = segment.start; i < segment.end; i += 1) {
        result.push(records[i]!)
      }
    }
    return result
  }

  const budgets = segments.map(segment => Math.min(segment.end - segment.start, 2))
  let usedBudget = budgets.reduce((sum, count) => sum + count, 0)
  const remainingBudget = Math.max(0, maxPoints - usedBudget)
  const totalExcess = segments.reduce(
    (sum, segment, index) => sum + Math.max(0, (segment.end - segment.start) - budgets[index]!),
    0
  )

  if (remainingBudget > 0 && totalExcess > 0) {
    for (let i = 0; i < segments.length; i += 1) {
      const length = segments[i]!.end - segments[i]!.start
      const excess = Math.max(0, length - budgets[i]!)
      if (excess === 0) {
        continue
      }
      const extra = Math.min(excess, Math.floor((remainingBudget * excess) / totalExcess))
      budgets[i]! += extra
      usedBudget += extra
    }

    let leftover = maxPoints - usedBudget
    for (let i = 0; i < segments.length && leftover > 0; i += 1) {
      const length = segments[i]!.end - segments[i]!.start
      const room = length - budgets[i]!
      if (room > 0) {
        const give = Math.min(room, leftover)
        budgets[i]! += give
        leftover -= give
      }
    }
  }

  const result: ChartDataRecord[] = []
  for (let s = 0; s < segments.length; s += 1) {
    const segment = segments[s]!
    if (s > 0) {
      result.push(createGapRecord(records[segments[s - 1]!.end - 1]!, records[segment.start]!))
    }
    downsampleSegment(records, segment.start, segment.end, budgets[s]!, result)
  }
  return result
}
