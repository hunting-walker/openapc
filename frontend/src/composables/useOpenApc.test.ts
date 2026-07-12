import { mount, type VueWrapper } from '@vue/test-utils'
import { defineComponent, h, nextTick } from 'vue'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { useOpenApc } from './useOpenApc'

type OpenApcStore = ReturnType<typeof useOpenApc>

let wrapper: VueWrapper | null = null

beforeEach(() => {
  sessionStorage.clear()
  vi.useFakeTimers()
})

afterEach(() => {
  wrapper?.unmount()
  wrapper = null
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('useOpenApc', () => {
  it('connects, stores the session token, and refreshes on its polling interval', async () => {
    const fetchMock = vi.fn().mockImplementation(successfulApiResponse)
    vi.stubGlobal('fetch', fetchMock)
    const store = mountStore()
    store.tokenDraft.value = 'secret'

    await store.connect()
    await nextTick()

    expect(store.connected.value).toBe(true)
    expect(store.health.value?.status).toBe('healthy')
    expect(sessionStorage.getItem('openapc.token')).toBe('secret')
    const healthCalls = countRequests(fetchMock, '/api/v1/health')

    await vi.advanceTimersByTimeAsync(5000)

    expect(countRequests(fetchMock, '/api/v1/health')).toBeGreaterThan(healthCalls)
  })

  it('clears the session after a 401 response', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(jsonResponse(
      { error: 'missing or invalid bearer token' },
      401
    )))
    const store = mountStore()
    store.tokenDraft.value = 'bad-token'

    await store.connect()

    expect(store.connected.value).toBe(false)
    expect(sessionStorage.getItem('openapc.token')).toBeNull()
    expect(store.error.value).toBe('missing or invalid bearer token')
  })

  it('does not send event mutations when API writes are disabled', async () => {
    const fetchMock = vi.fn().mockImplementation(successfulApiResponse)
    vi.stubGlobal('fetch', fetchMock)
    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    await nextTick()
    const callsBefore = fetchMock.mock.calls.length
    const event = store.events.value[0]

    await store.markEventRead(event)
    await store.deleteEvent(event)

    expect(fetchMock).toHaveBeenCalledTimes(callsBefore)
  })

  it('requires explicit confirmation before scheduling output shutdown', async () => {
    const fetchMock = vi.fn().mockImplementation(successfulApiResponse)
    vi.stubGlobal('fetch', fetchMock)
    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    await nextTick()
    if (!store.config.value) {
      throw new Error('config was not loaded')
    }
    store.config.value.web.allow_power_off = true
    const callsBefore = fetchMock.mock.calls.length

    await store.scheduleOutputShutdown()
    expect(fetchMock).toHaveBeenCalledTimes(callsBefore)

    store.confirmPowerOff.value = true
    await store.scheduleOutputShutdown()
    expect(countRequests(fetchMock, '/api/v1/ups/output-shutdowns')).toBe(1)
    expect(store.confirmPowerOff.value).toBe(false)
  })
})

function mountStore(): OpenApcStore {
  let store: OpenApcStore | undefined
  wrapper = mount(defineComponent({
    setup() {
      store = useOpenApc()
      return () => h('div')
    }
  }))
  if (!store) {
    throw new Error('OpenAPC store was not created')
  }
  return store
}

function successfulApiResponse(input: RequestInfo | URL): Promise<Response> {
  const path = String(input)
  const responses: Record<string, unknown> = {
    '/api/v1/health': {
      service: 'openapc',
      version: '0.1.0',
      api_version: 'v1',
      status: 'healthy',
      driver: 'mock',
      line_state: 'online',
      latest_snapshot_timestamp_secs: 1,
      last_successful_snapshot_timestamp_secs: 1,
      snapshot_age_secs: 0,
      stale_after_secs: 15
    },
    '/api/v1/ups/snapshot': {
      driver: 'mock',
      timestamp_secs: 1,
      snapshot: {
        line_state: 'online',
        battery_capacity_percent: 100,
        battery_voltage_volts: 24,
        runtime_remaining_secs: 3600,
        load_percent: 10,
        energy_kwh: 0,
        model: 'Mock UPS',
        serial: 'test',
        raw_status: null
      },
      shutdown_status: {
        kind: 'idle', scheduled_at_secs: null, due_at_secs: null, total_delay_secs: null
      },
      runtime_calibration_status: {
        kind: 'idle', started_at_secs: null, finished_at_secs: null,
        updated_at_secs: null, status_value: null, status: null
      }
    },
    '/api/v1/config': {
      agent: { poll_interval_secs: 1 },
      history: { retention_hours: 24, log_file: null },
      ups: {
        driver: 'mock', low_runtime_secs: 300, low_battery_percent: 15,
        output_load_threshold_percent: 100, turn_off_on_shutdown: false,
        turn_off_delay_secs: 120, mock_state_file: null, serial_port: null,
        serial_baud_rate: null, usb_device: null, usb_report_id: 0, usb_report_size: 64
      },
      shutdown: { execute: false, delay_secs: 60, grace_secs: 10 },
      notify: { all: false },
      web: {
        enabled: true, bind: '127.0.0.1:6547', token_configured: true,
        allow_writes: false, allow_power_off: false
      }
    },
    '/api/v1/config/general-settings': { settings: [] },
    '/api/v1/ups/history': { points: [] },
    '/api/v1/powerchute/settings': { settings: [] },
    '/api/v1/ups/shutdown-target': { target: 'mock', current: 0 },
    '/api/v1/ups/output-shutdowns': {
      target: 'mock', delay_secs: 120, written: 120, current: 120
    },
    '/api/v1/events': {
      events: [{
        id: 'event-1', read: false, timestamp_secs: 1, kind: 'info',
        severity: 'neutral', message: 'test event'
      }]
    }
  }
  return Promise.resolve(jsonResponse(responses[path] ?? {}))
}

function countRequests(fetchMock: ReturnType<typeof vi.fn>, path: string): number {
  return fetchMock.mock.calls.filter(call => String(call[0]) === path).length
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' }
  })
}
