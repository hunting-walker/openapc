import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { defineComponent, h, nextTick } from 'vue'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { mergeHistoryPoints, useOpenApc } from './useOpenApc'
import { eventIcon, eventKindMatchesFilter, parseOptionalInt } from '../utils/openapc'

type OpenApcStore = ReturnType<typeof useOpenApc>

let wrapper: VueWrapper | null = null

beforeEach(() => {
  sessionStorage.clear()
  localStorage.clear()
  vi.useFakeTimers()
})

afterEach(() => {
  wrapper?.unmount()
  wrapper = null
  vi.restoreAllMocks()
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

  it('stores a remembered key outside the browser session', async () => {
    vi.stubGlobal('fetch', vi.fn().mockImplementation(successfulApiResponse))
    const store = mountStore()
    store.tokenDraft.value = 'remembered-secret'
    store.apiBaseDraft.value = 'http://127.0.0.1:6547'
    store.rememberKey.value = true

    await store.connect()

    expect(localStorage.getItem('openapc.token')).toBe('remembered-secret')
    expect(localStorage.getItem('openapc.apiBase')).toBe('http://127.0.0.1:6547')
    expect(localStorage.getItem('openapc.rememberKey')).toBe('true')
    expect(sessionStorage.getItem('openapc.token')).toBeNull()
  })

  it('restores a remembered key on the next browser session', async () => {
    localStorage.setItem('openapc.token', 'remembered-secret')
    localStorage.setItem('openapc.apiBase', 'http://127.0.0.1:6547')
    localStorage.setItem('openapc.rememberKey', 'true')
    vi.stubGlobal('fetch', vi.fn().mockImplementation(successfulApiResponse))

    const store = mountStore()
    await nextTick()
    await flushPromises()

    expect(store.rememberKey.value).toBe(true)
    expect(store.tokenDraft.value).toBe('remembered-secret')
    expect(store.apiBaseDraft.value).toBe('http://127.0.0.1:6547')
    expect(store.connected.value).toBe(true)
  })

  it('clears the session after a 401 response', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(jsonResponse(
      { error: 'missing or invalid bearer token' },
      401
    )))
    const store = mountStore()
    store.tokenDraft.value = 'bad-token'
    store.rememberKey.value = true

    await store.connect()

    expect(store.connected.value).toBe(false)
    expect(sessionStorage.getItem('openapc.token')).toBeNull()
    expect(localStorage.getItem('openapc.token')).toBeNull()
    expect(localStorage.getItem('openapc.rememberKey')).toBeNull()
    expect(store.error.value).toBe('missing or invalid bearer token')
  })

  it('keeps key permissions available while UPS telemetry is starting', async () => {
    vi.stubGlobal('fetch', vi.fn().mockImplementation((input: RequestInfo | URL) => {
      const path = new URL(String(input), 'http://openapc.test').pathname
      if (path === '/api/v1/ups/snapshot') {
        return jsonResponse({ error: 'UPS snapshot is not available yet' }, 503)
      }
      return successfulApiResponse(input)
    }))
    const store = mountStore()
    store.tokenDraft.value = 'secret'

    await store.connect()

    expect(store.connected.value).toBe(true)
    expect(store.authSession.value?.key_name).toBe('viewer')
    expect(store.authSession.value?.access).toBe('read-only')
    expect(store.error.value).toBe('UPS snapshot is not available yet')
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

  it('uses the effective permissions reported by the authenticated session', async () => {
    vi.stubGlobal('fetch', vi.fn().mockImplementation(successfulApiResponse))
    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    if (!store.config.value || !store.authSession.value) {
      throw new Error('connection data was not loaded')
    }

    expect(store.canWrite.value).toBe(false)

    store.authSession.value.can_write = true
    expect(store.canWrite.value).toBe(true)

    store.authSession.value.can_write = false
    expect(store.canWrite.value).toBe(false)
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
    if (!store.authSession.value) {
      throw new Error('auth session was not loaded')
    }
    store.authSession.value.access = 'power-off'
    store.authSession.value.can_power_off = true
    const callsBefore = fetchMock.mock.calls.length

    await store.scheduleOutputShutdown()
    expect(fetchMock).toHaveBeenCalledTimes(callsBefore)

    store.confirmPowerOff.value = true
    await store.scheduleOutputShutdown()
    expect(countRequests(fetchMock, '/api/v1/ups/output-shutdowns')).toBe(1)
    expect(store.confirmPowerOff.value).toBe(false)
  })

  it('sends test notification requests only when write access is enabled', async () => {
    const fetchMock = vi.fn().mockImplementation(successfulApiResponse)
    vi.stubGlobal('fetch', fetchMock)
    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    await nextTick()
    if (!store.authSession.value) {
      throw new Error('auth session was not loaded')
    }

    await store.sendTestNotification('bark')
    expect(countRequests(fetchMock, '/api/v1/notify/test')).toBe(0)

    store.authSession.value.can_write = true
    await store.sendTestNotification('bark')
    expect(countRequests(fetchMock, '/api/v1/notify/test')).toBe(1)
    expect(store.actionResult.value).toContain('bark (12ms)')
  })

  it('loads and saves notification defaults and channels through the notify management API', async () => {
    const fetchMock = vi.fn().mockImplementation(successfulApiResponse)
    vi.stubGlobal('fetch', fetchMock)
    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    await store.refreshNotifyConfig()
    await nextTick()
    if (!store.authSession.value) {
      throw new Error('auth session was not loaded')
    }

    expect(store.notifyConfig.value?.effective_hostname).toBe('nas-01')
    expect(store.notifyChannels.value).toHaveLength(1)

    store.authSession.value.can_write = true
    store.notifyDefaultsDraft.hostname = 'nas-02'
    store.notifyDefaultsDraft.timeout_secs = '12'
    store.notifyDefaultsDraft.proxy = 'http://invalid-proxy:8080'
    const invalidProxySave = await store.saveNotifySettings()
    expect(invalidProxySave).toBe(false)
    expect(store.error.value).toContain('socks5://')

    store.notifyDefaultsDraft.proxy = 'socks5h://u1:p1@127.0.0.1:1080'
    const savedDefaults = await store.saveNotifySettings()
    expect(savedDefaults).toBe(true)
    expect(countRequests(fetchMock, '/api/v1/notify/settings')).toBe(1)
    const settingsCall = fetchMock.mock.calls.find(call => String(call[0]) === '/api/v1/notify/settings')
    const settingsBody = JSON.parse(String((settingsCall?.[1] as RequestInit | undefined)?.body ?? '{}'))
    expect(settingsBody.proxy).toBe('socks5h://u1:p1@127.0.0.1:1080')
    expect(store.notifyDefaultsDraft.proxy).toBe('')

    store.notifyDefaultsDraft.clear_proxy = true
    const clearedDefaults = await store.saveNotifySettings()
    expect(clearedDefaults).toBe(true)
    const settingsCalls = fetchMock.mock.calls
      .filter(call => String(call[0]) === '/api/v1/notify/settings')
    const clearSettingsCall = settingsCalls[settingsCalls.length - 1]
    const clearSettingsBody = JSON.parse(String((clearSettingsCall?.[1] as RequestInit | undefined)?.body ?? '{}'))
    expect(clearSettingsBody.clear_proxy).toBe(true)

    const added = await store.createNotifyChannel({
      name: 'feishu',
      kind: 'webhook',
      enabled: true,
      events: ['on_battery', 'online'],
      timeout_secs: null,
      cooldown_secs: 30,
      proxy: 'direct',
      webhook: {
        preset: 'feishu',
        url: 'https://open.feishu.cn/open-apis/bot/v2/hook/test'
      }
    })
    expect(added).toBe(true)
    expect(countRequests(fetchMock, '/api/v1/notify/channels')).toBe(1)

    const addedWeComApp = await store.createNotifyChannel({
      name: 'wecom-ops',
      kind: 'wecom_app',
      enabled: true,
      events: ['on_battery', 'online'],
      timeout_secs: 10,
      cooldown_secs: 60,
      proxy: 'socks5://127.0.0.1:1080',
      wecom_app: {
        corpid: 'ww123456',
        corpsecret: 'app-secret',
        agentid: 1000002,
        msgtype: 'textcard',
        touser: '@all',
        card_url: 'https://nas.example.com/ups'
      }
    })
    expect(addedWeComApp).toBe(true)
    expect(countRequests(fetchMock, '/api/v1/notify/channels')).toBe(2)

    const toggledWeComApp = await store.toggleNotifyChannel({
      name: 'wecom-ops',
      kind: 'wecom_app',
      enabled: true,
      editable: true,
      detail: 'agentid=1000002 (textcard)',
      events: ['on_battery', 'online'],
      timeout_secs: 10,
      cooldown_secs: 60,
      effective_cooldown_secs: 60,
      proxy_configured: true,
      proxy_source: 'inline',
      proxy_file: null,
      proxy_preview: 'socks5://127.0.0.1:1080',
      webhook: null,
      wecom_app: {
        corpid: 'ww123456',
        corpsecret_configured: true,
        corpsecret_source: 'inline',
        corpsecret_file: null,
        agentid: 1000002,
        msgtype: 'textcard',
        touser: '@all',
        toparty: null,
        totag: null,
        effective_touser: '@all',
        safe: false,
        enable_duplicate_check: true,
        duplicate_check_interval: 300,
        card_url: 'https://nas.example.com/ups',
        api_base_url: null
      },
      command: null,
      email: null
    }, false)
    expect(toggledWeComApp).toBe(true)
    const toggleCall = fetchMock.mock.calls.find(call => String(call[0]) === '/api/v1/notify/channels/wecom-ops')
    expect(toggleCall).toBeTruthy()
    const toggleBody = JSON.parse(String((toggleCall?.[1] as RequestInit | undefined)?.body ?? '{}'))
    expect(toggleBody.wecom_app.corpid).toBe('ww123456')
    expect(toggleBody.wecom_app.corpsecret).toBeUndefined()
    expect(toggleBody.wecom_app.card_url).toBe('https://nas.example.com/ups')
    expect(toggleBody.proxy).toBeUndefined()
    expect(toggleBody.clear_proxy).toBeUndefined()

    const toggledWeComCardWebhook = await store.toggleNotifyChannel({
      name: 'wecom-card',
      kind: 'webhook',
      enabled: true,
      editable: true,
      detail: 'preset=wecom_template_card',
      events: ['on_battery'],
      timeout_secs: null,
      cooldown_secs: null,
      effective_cooldown_secs: 60,
      webhook: {
        preset: 'wecom_template_card',
        url_configured: true,
        url_source: 'inline',
        url_file: null,
        url_preview: 'https://qyapi.weixin.qq.com/...',
        bearer_token_configured: false,
        bearer_token_file: null,
        chat_id: null,
        card_url: 'https://nas.example.com/ups',
        header_names: []
      },
      wecom_app: null,
      command: null,
      email: null
    }, false)
    expect(toggledWeComCardWebhook).toBe(true)
    const cardToggleCall = fetchMock.mock.calls.find(call => String(call[0]) === '/api/v1/notify/channels/wecom-card')
    const cardToggleBody = JSON.parse(String((cardToggleCall?.[1] as RequestInit | undefined)?.body ?? '{}'))
    expect(cardToggleBody.webhook.card_url).toBe('https://nas.example.com/ups')
  })

  it('handles numeric and cleared values in notification inputs and defaults', async () => {
    expect(parseOptionalInt(465, 'Port', 1, 65535)).toBe(465)
    expect(parseOptionalInt(0, 'Cooldown', 0)).toBe(0)
    expect(parseOptionalInt(' 587 ', 'Port', 1, 65535)).toBe(587)
    expect(parseOptionalInt('', 'Port', 1, 65535)).toBeNull()
    expect(parseOptionalInt(null, 'Port', 1, 65535)).toBeNull()
    expect(parseOptionalInt(undefined, 'Port', 1, 65535)).toBeNull()
    expect(() => parseOptionalInt(0, 'Port', 1, 65535)).toThrow(/between 1 and 65535/)
    expect(() => parseOptionalInt(65536, 'Port', 1, 65535)).toThrow(/between 1 and 65535/)
    expect(() => parseOptionalInt(12.5, 'Port', 1, 65535)).toThrow(/integer/)
    expect(() => parseOptionalInt('abc', 'Port', 1, 65535)).toThrow(/integer/)

    const fetchMock = vi.fn().mockImplementation(successfulApiResponse)
    vi.stubGlobal('fetch', fetchMock)
    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    await store.refreshNotifyConfig()
    if (!store.authSession.value) {
      throw new Error('auth session was not loaded')
    }
    store.authSession.value.can_write = true

    store.notifyDefaultsDraft.timeout_secs = 15
    store.notifyDefaultsDraft.cooldown_secs = 0
    expect(await store.saveNotifySettings()).toBe(true)
    expect(countRequests(fetchMock, '/api/v1/notify/settings')).toBe(1)

    store.notifyDefaultsDraft.cooldown_secs = ''
    expect(await store.saveNotifySettings()).toBe(false)
    expect(store.error.value).toContain('Cooldown must be a non-negative integer')
    expect(countRequests(fetchMock, '/api/v1/notify/settings')).toBe(1)
  })

  it('keeps refresh and action loading silent during background polling, uses incremental history, and skips hidden tabs', async () => {
    const fetchMock = vi.fn().mockImplementation((input: RequestInfo | URL) => {
      const url = new URL(String(input), 'http://openapc.test')
      if (url.pathname === '/api/v1/ups/history') {
        const since = url.searchParams.get('since_secs')
        return Promise.resolve(jsonResponse({
          points: since
            ? [{
                timestamp_secs: 105,
                battery_capacity_percent: 99,
                runtime_remaining_secs: 3500,
                load_percent: 12,
                line_state: 'online'
              }]
            : [{
                timestamp_secs: 100,
                battery_capacity_percent: 100,
                runtime_remaining_secs: 3600,
                load_percent: 10,
                line_state: 'online'
              }]
        }))
      }
      return successfulApiResponse(input)
    })
    vi.stubGlobal('fetch', fetchMock)

    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    await flushPromises()

    expect(store.liveTransport.value).toBe('polling')
    expect(store.manualRefreshing.value).toBe(false)
    const configCallsAfterConnect = countRequests(fetchMock, '/api/v1/config')
    const shutdownTargetCallsAfterConnect = countRequests(fetchMock, '/api/v1/ups/shutdown-target')

    await vi.advanceTimersByTimeAsync(5000)
    await flushPromises()

    expect(store.manualRefreshing.value).toBe(false)
    expect(store.isActionPending('control:self-test')).toBe(false)
    expect(countRequests(fetchMock, '/api/v1/config')).toBe(configCallsAfterConnect)
    expect(countRequests(fetchMock, '/api/v1/ups/shutdown-target')).toBe(shutdownTargetCallsAfterConnect)
    expect(countRequests(fetchMock, '/api/v1/ups/history?since_secs=100')).toBeGreaterThanOrEqual(1)
    expect(store.history.value?.points.map(point => point.timestamp_secs)).toEqual([100, 105])

    const visibilitySpy = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden')
    const healthCallsBeforeHidden = countRequests(fetchMock, '/api/v1/health')
    await vi.advanceTimersByTimeAsync(5000)
    expect(countRequests(fetchMock, '/api/v1/health')).toBe(healthCallsBeforeHidden)
    visibilitySpy.mockRestore()
  })

  it('streams SSE updates without polling and falls back to polling when the stream closes', async () => {
    const encoder = new TextEncoder()
    const streamHandle: { controller?: ReadableStreamDefaultController<Uint8Array> } = {}
    let streamCalls = 0
    const fetchMock = vi.fn().mockImplementation((input: RequestInfo | URL) => {
      const url = new URL(String(input), 'http://openapc.test')
      if (url.pathname === '/api/v1/stream') {
        streamCalls += 1
        if (streamCalls === 1) {
          const body = new ReadableStream<Uint8Array>({
            start(controller) {
              streamHandle.controller = controller
            }
          })
          return Promise.resolve(new Response(body, {
            status: 200,
            headers: { 'Content-Type': 'text/event-stream' }
          }))
        }
        return Promise.resolve(jsonResponse({ error: 'temporary' }, 503))
      }
      return successfulApiResponse(input)
    })
    vi.stubGlobal('fetch', fetchMock)

    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    await flushPromises()

    expect(store.liveTransport.value).toBe('sse')
    const healthCallsOnConnect = countRequests(fetchMock, '/api/v1/health')

    await vi.advanceTimersByTimeAsync(10000)
    expect(countRequests(fetchMock, '/api/v1/health')).toBe(healthCallsOnConnect)

    streamHandle.controller?.enqueue(encoder.encode(
      'event: snapshot\ndata: ' + JSON.stringify({
        health: {
          service: 'openapc',
          version: '0.1.0',
          api_version: 'v1',
          status: 'healthy',
          driver: 'mock',
          line_state: 'online',
          latest_snapshot_timestamp_secs: 200,
          last_successful_snapshot_timestamp_secs: 200,
          snapshot_age_secs: 0,
          stale_after_secs: 15
        },
        snapshot: {
          driver: 'mock',
          timestamp_secs: 200,
          snapshot: {
            line_state: 'online',
            battery_capacity_percent: 87,
            battery_voltage_volts: 24,
            runtime_remaining_secs: 3000,
            load_percent: 18,
            energy_kwh: 0.2,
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
        history_point: {
          timestamp_secs: 200,
          battery_capacity_percent: 87,
          runtime_remaining_secs: 3000,
          load_percent: 18,
          line_state: 'online'
        }
      }) + '\n\n'
    ))
    streamHandle.controller?.enqueue(encoder.encode(
      'event: events\ndata: ' + JSON.stringify({
        kind: 'added',
        event: {
          id: 'event-2',
          read: false,
          timestamp_secs: 200,
          kind: 'info',
          severity: 'neutral',
          message: 'stream added event'
        }
      }) + '\n\n'
    ))
    streamHandle.controller?.enqueue(encoder.encode(
      'event: events\ndata: ' + JSON.stringify({
        kind: 'read_changed',
        id: 'event-1',
        read: true
      }) + '\n\n'
    ))
    streamHandle.controller?.enqueue(encoder.encode(
      'event: config\ndata: ' + JSON.stringify({
        config: {
          agent: { poll_interval_secs: 10 },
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
        }
      }) + '\n\n'
    ))
    await flushPromises()

    expect(store.snapshot.value?.battery_capacity_percent).toBe(87)
    expect(store.history.value?.points.map(point => point.timestamp_secs)).toEqual([200])
    expect(store.events.value.map(event => event.id)).toEqual(['event-1', 'event-2'])
    expect(store.events.value.find(event => event.id === 'event-1')?.read).toBe(true)
    expect(store.config.value?.agent.poll_interval_secs).toBe(10)
    expect(store.manualRefreshing.value).toBe(false)

    streamHandle.controller?.close()
    await flushPromises()

    expect(store.liveTransport.value).toBe('polling')
    await vi.advanceTimersByTimeAsync(10000)
    expect(countRequests(fetchMock, '/api/v1/health')).toBeGreaterThan(healthCallsOnConnect)
  })

  it('disconnects if the SSE stream returns 401', async () => {
    vi.stubGlobal('fetch', vi.fn().mockImplementation((input: RequestInfo | URL) => {
      const path = new URL(String(input), 'http://openapc.test').pathname
      if (path === '/api/v1/stream') {
        return Promise.resolve(jsonResponse({ error: 'missing or invalid bearer token' }, 401))
      }
      return successfulApiResponse(input)
    }))

    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    await flushPromises()

    expect(store.connected.value).toBe(false)
    expect(store.liveTransport.value).toBe('idle')
    expect(store.error.value).toBe('missing or invalid bearer token')
  })

  it('keeps existing events on transient live refresh failure and isolates per-action pending state', async () => {
    let failLiveRefresh = false
    let resolveSelfTest: ((response: Response) => void) | undefined
    vi.stubGlobal('fetch', vi.fn().mockImplementation((input: RequestInfo | URL, init?: RequestInit) => {
      const path = new URL(String(input), 'http://openapc.test').pathname
      if (init?.method === 'POST' && path === '/api/v1/ups/self-tests') {
        return new Promise<Response>((resolve) => {
          resolveSelfTest = resolve
        })
      }
      if (failLiveRefresh && (path === '/api/v1/health' || path === '/api/v1/events')) {
        return Promise.resolve(jsonResponse({ error: 'backend hiccup' }, 500))
      }
      return successfulApiResponse(input)
    }))

    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    await flushPromises()
    expect(store.events.value).toHaveLength(1)

    failLiveRefresh = true
    await store.refreshLiveData({ includeEvents: true })
    await flushPromises()
    expect(store.error.value).toBe('backend hiccup')
    expect(store.eventsError.value).toBe('backend hiccup')
    expect(store.events.value).toHaveLength(1)

    failLiveRefresh = false
    if (!store.authSession.value) {
      throw new Error('auth session was not loaded')
    }
    store.authSession.value.can_write = true

    const commandPromise = store.runTestCommand('self-test')
    expect(store.isActionPending('control:self-test')).toBe(true)
    expect(store.isActionPending('control:runtime-calibration')).toBe(false)
    expect(store.manualRefreshing.value).toBe(false)

    resolveSelfTest?.(jsonResponse({
      command: 'self-test',
      target: 'mock',
      written: 1,
      current: 1,
      status: 'running'
    }))
    await commandPromise
    await flushPromises()

    expect(store.isActionPending('control:self-test')).toBe(false)
  })

  it('keeps other core endpoints when snapshot returns 503 and lazy-loads secondary endpoints', async () => {
    const fetchMock = vi.fn().mockImplementation((input: RequestInfo | URL) => {
      const path = new URL(String(input), 'http://openapc.test').pathname
      if (path === '/api/v1/ups/snapshot') {
        return jsonResponse({ error: 'UPS snapshot is not available yet' }, 503)
      }
      return successfulApiResponse(input)
    })
    vi.stubGlobal('fetch', fetchMock)

    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    await flushPromises()

    expect(store.connected.value).toBe(true)
    expect(store.health.value?.status).toBe('healthy')
    expect(store.config.value?.ups.driver).toBe('mock')
    expect(store.events.value).toHaveLength(1)
    expect(store.error.value).toBe('UPS snapshot is not available yet')

    expect(countRequests(fetchMock, '/api/v1/notify/config')).toBe(0)
    expect(countRequests(fetchMock, '/api/v1/ups/shutdown-target')).toBe(0)
    expect(countRequests(fetchMock, '/api/v1/config/general-settings')).toBe(0)
    expect(countRequests(fetchMock, '/api/v1/powerchute/settings')).toBe(0)

    await Promise.all([
      store.ensureGeneralConfigSettings(),
      store.ensureGeneralConfigSettings(),
      store.ensureSettings(),
      store.ensureSettings()
    ])
    expect(countRequests(fetchMock, '/api/v1/config/general-settings')).toBe(1)
    expect(countRequests(fetchMock, '/api/v1/powerchute/settings')).toBe(1)
  })

  it('keeps SSE alive on keep-alive comments and reconnects after 55s of inactivity', async () => {
    const encoder = new TextEncoder()
    const streamControllers: Array<ReadableStreamDefaultController<Uint8Array>> = []
    let streamCalls = 0
    const fetchMock = vi.fn().mockImplementation((input: RequestInfo | URL) => {
      const url = new URL(String(input), 'http://openapc.test')
      if (url.pathname === '/api/v1/stream') {
        streamCalls += 1
        const body = new ReadableStream<Uint8Array>({
          start(controller) {
            streamControllers.push(controller)
          }
        })
        return Promise.resolve(new Response(body, {
          status: 200,
          headers: { 'Content-Type': 'text/event-stream' }
        }))
      }
      return successfulApiResponse(input)
    })
    vi.stubGlobal('fetch', fetchMock)

    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    await flushPromises()

    expect(store.liveTransport.value).toBe('sse')
    expect(streamCalls).toBe(1)

    await vi.advanceTimersByTimeAsync(40_000)
    streamControllers[0]?.enqueue(encoder.encode(': keep-alive\n\n'))
    await flushPromises()

    await vi.advanceTimersByTimeAsync(40_000)
    expect(store.liveTransport.value).toBe('sse')
    expect(streamCalls).toBe(1)

    await vi.advanceTimersByTimeAsync(15_500)
    await flushPromises()

    expect(store.liveTransport.value).toBe('polling')
    expect(streamCalls).toBe(1)
    await vi.advanceTimersByTimeAsync(1500)
    await flushPromises()
    expect(streamCalls).toBe(2)
    expect(store.liveTransport.value).toBe('sse')
  })

  it('disconnects immediately when a domain write request receives 401', async () => {
    vi.stubGlobal('fetch', vi.fn().mockImplementation((input: RequestInfo | URL, init?: RequestInit) => {
      const path = new URL(String(input), 'http://openapc.test').pathname
      if (init?.method === 'POST' && path === '/api/v1/ups/self-tests') {
        return Promise.resolve(jsonResponse({ error: 'token revoked' }, 401))
      }
      return successfulApiResponse(input)
    }))

    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    await flushPromises()
    if (!store.authSession.value) {
      throw new Error('auth session missing')
    }
    store.authSession.value.can_write = true

    await store.runTestCommand('self-test')
    expect(store.connected.value).toBe(false)
    expect(store.error.value).toBe('token revoked')
  })

  it('advances event time window cutoff reactively and merges history fast paths', async () => {
    const startMs = Date.UTC(2026, 5, 1, 12, 0, 0)
    vi.setSystemTime(startMs)
    const eventTs = Math.floor(startMs / 1000) - 600
    vi.stubGlobal('fetch', vi.fn().mockImplementation((input: RequestInfo | URL) => {
      const path = new URL(String(input), 'http://openapc.test').pathname
      if (path === '/api/v1/events') {
        return Promise.resolve(jsonResponse({
          events: [{
            id: 'recent-1',
            read: false,
            timestamp_secs: eventTs,
            kind: 'info',
            severity: 'neutral',
            message: 'recent event'
          }]
        }))
      }
      return successfulApiResponse(input)
    }))

    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    await flushPromises()

    store.eventWindow.value = '1h'
    expect(store.displayedEvents.value).toHaveLength(1)

    await vi.advanceTimersByTimeAsync(2 * 3600 * 1000)
    await flushPromises()
    expect(store.displayedEvents.value).toHaveLength(0)

    const p1 = { timestamp_secs: 100, battery_capacity_percent: 90, runtime_remaining_secs: 3000, load_percent: 10, line_state: 'online' as const }
    const p2 = { timestamp_secs: 200, battery_capacity_percent: 89, runtime_remaining_secs: 2900, load_percent: 12, line_state: 'online' as const }
    const p3 = { timestamp_secs: 4000, battery_capacity_percent: 88, runtime_remaining_secs: 2800, load_percent: 14, line_state: 'online' as const }
    const p2Updated = { ...p2, load_percent: 15 }

    expect(mergeHistoryPoints([p1, p2], [p2], 1).changed).toBe(false)
    const updatedTail = mergeHistoryPoints([p1, p2], [p2Updated], 1)
    expect(updatedTail.changed).toBe(true)
    expect(updatedTail.points[1]?.load_percent).toBe(15)

    const appended = mergeHistoryPoints([p1, p2], [p3], 1)
    expect(appended.changed).toBe(true)
    expect(appended.points.map(point => point.timestamp_secs)).toEqual([4000])
  })

  it('surfaces a warning banner when health reports shared UPS device conflicts', async () => {
    vi.stubGlobal('fetch', vi.fn().mockImplementation((input: RequestInfo | URL) => {
      const path = new URL(String(input), 'http://openapc.test').pathname
      if (path === '/api/v1/health') {
        return jsonResponse({
          service: 'openapc',
          version: '0.1.0',
          api_version: 'v1',
          status: 'healthy',
          driver: 'hiddev-usb',
          line_state: 'online',
          latest_snapshot_timestamp_secs: 1,
          last_successful_snapshot_timestamp_secs: 1,
          snapshot_age_secs: 0,
          stale_after_secs: 15,
          device_conflicts: [{
            pid: 1234,
            process_name: 'upowerd',
            device_path: '/dev/usb/hiddev0'
          }]
        })
      }
      return successfulApiResponse(input)
    }))

    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    await nextTick()

    const banner = store.dashboardBanners.value.find(item => item.key === 'device-conflict')
    expect(banner).toBeDefined()
    expect(banner?.tone).toBe('warning')
    expect(banner?.detail).toContain('upowerd (pid 1234)')
    expect(banner?.detail).toContain('suspend/hibernate')

    const conflictEvent = {
      id: 'conflict-1',
      read: false,
      timestamp_secs: 100,
      kind: 'device_conflict',
      severity: 'warning' as const,
      message: 'UPS device /dev/usb/hiddev0 is also open in another process: upowerd (pid 1234)'
    }
    expect(eventIcon(conflictEvent)).toBe('i-lucide-triangle-alert')
    expect(eventKindMatchesFilter(conflictEvent, 'communication')).toBe(true)
    expect(eventKindMatchesFilter(conflictEvent, 'power')).toBe(false)
  })

  it('rejects empty/invalid shutdownSeconds, resets confirmPowerOff on edit, and enforces single-flight controls', async () => {
    let resolveSelfTest: ((response: Response) => void) | undefined
    const fetchMock = vi.fn().mockImplementation((input: RequestInfo | URL, init?: RequestInit) => {
      const path = new URL(String(input), 'http://openapc.test').pathname
      if (init?.method === 'POST' && path === '/api/v1/ups/self-tests') {
        return new Promise<Response>((resolve) => {
          resolveSelfTest = resolve
        })
      }
      return successfulApiResponse(input)
    })
    vi.stubGlobal('fetch', fetchMock)

    const store = mountStore()
    store.tokenDraft.value = 'secret'
    await store.connect()
    await flushPromises()
    if (!store.authSession.value) {
      throw new Error('auth session missing')
    }
    store.authSession.value.can_write = true
    store.authSession.value.can_power_off = true

    store.confirmPowerOff.value = true
    store.shutdownSeconds.value = ''
    await nextTick()
    expect(store.confirmPowerOff.value).toBe(false)

    store.confirmPowerOff.value = true
    await store.scheduleOutputShutdown()
    expect(countRequests(fetchMock, '/api/v1/ups/output-shutdowns')).toBe(0)
    expect(store.error.value).toContain('non-negative integer')

    const firstTest = store.runTestCommand('self-test')
    const duplicateTest = store.runTestCommand('self-test')
    expect(countRequests(fetchMock, '/api/v1/ups/self-tests')).toBe(1)

    resolveSelfTest?.(jsonResponse({
      command: 'self-test',
      target: 'mock',
      written: 1,
      current: 1,
      status: 'running'
    }))
    await Promise.all([firstTest, duplicateTest])
    expect(countRequests(fetchMock, '/api/v1/ups/self-tests')).toBe(1)
  })

  it('validates apiBase, probes auth before persisting connection, resets drafts, and guards stale SSE 401s', async () => {
    const store = mountStore()
    store.tokenDraft.value = 'secret'
    store.apiBaseDraft.value = 'ftp://invalid.example'
    await store.connect()
    expect(store.connected.value).toBe(false)
    expect(store.error.value).toContain('http:// or https://')
    expect(sessionStorage.getItem('openapc.token')).toBeNull()

    vi.stubGlobal('fetch', vi.fn().mockRejectedValue(new Error('network down')))
    store.apiBaseDraft.value = ''
    await store.connect()
    expect(store.connected.value).toBe(false)
    expect(store.error.value).toContain('network down')
    expect(sessionStorage.getItem('openapc.token')).toBeNull()

    const streamControllers: Array<ReadableStreamDefaultController<Uint8Array>> = []
    let streamCount = 0
    vi.stubGlobal('fetch', vi.fn().mockImplementation((input: RequestInfo | URL) => {
      const path = new URL(String(input), 'http://openapc.test').pathname
      if (path === '/api/v1/stream') {
        streamCount += 1
        if (streamCount === 1) {
          return new Promise<Response>((resolve) => {
            setTimeout(() => resolve(jsonResponse({ error: 'old stream 401' }, 401)), 50)
          })
        }
        const body = new ReadableStream<Uint8Array>({
          start(controller) {
            streamControllers.push(controller)
          }
        })
        return Promise.resolve(new Response(body, {
          status: 200,
          headers: { 'Content-Type': 'text/event-stream' }
        }))
      }
      return successfulApiResponse(input)
    }))

    store.tokenDraft.value = 'token-one'
    await store.connect()
    expect(store.tokenDraft.value).toBe('')
    expect(store.connected.value).toBe(true)

    store.notifyDefaultsDraft.proxy = 'socks5h://user:pass@127.0.0.1:1080'
    store.tokenDraft.value = 'token-two'
    await store.connect()
    await flushPromises()
    expect(store.notifyDefaultsDraft.proxy).toBe('')

    await vi.advanceTimersByTimeAsync(100)
    await flushPromises()
    expect(store.connected.value).toBe(true)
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
  const path = new URL(String(input), 'http://openapc.test').pathname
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
      stale_after_secs: 15,
      device_conflicts: []
    },
    '/api/v1/auth/session': {
      key_name: 'viewer',
      access: 'read-only',
      can_read: true,
      can_write: false,
      can_power_off: false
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
    '/api/v1/notify/test': {
      results: [{ name: 'bark', kind: 'webhook', ok: true, error: null, duration_ms: 12 }]
    },
    '/api/v1/notify/config': mockNotifyManagementResponse(),
    '/api/v1/notify/settings': mockNotifyManagementResponse(),
    '/api/v1/notify/channels': mockNotifyManagementResponse(),
    '/api/v1/notify/channels/wecom-ops': mockNotifyManagementResponse(),
    '/api/v1/notify/channels/wecom-card': mockNotifyManagementResponse(),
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

function mockNotifyManagementResponse() {
  return {
    all: false,
    config_file: '/etc/openapc/notifications.toml',
    hostname: 'nas-01',
    effective_hostname: 'nas-01',
    timeout_secs: 8,
    cooldown_secs: 60,
    proxy_configured: false,
    proxy_source: 'none',
    proxy_file: null,
    proxy_preview: null,
    persisted: true,
    available_events: ['online', 'on_battery', 'low_battery'],
    default_events: ['online', 'on_battery', 'low_battery'],
    webhook_presets: ['generic', 'feishu', 'bark', 'wecom', 'wecom_markdown', 'wecom_markdown_v2', 'wecom_news', 'wecom_template_card'],
    wecom_app_msgtypes: ['text', 'textcard', 'markdown', 'news', 'template_card'],
    email_securities: ['starttls', 'tls', 'none'],
    channels: [{
      name: 'feishu',
      kind: 'webhook',
      enabled: true,
      editable: true,
      detail: 'preset=feishu · https://open.feishu.cn/...',
      events: ['online', 'on_battery'],
      timeout_secs: null,
      cooldown_secs: 60,
      effective_cooldown_secs: 60,
      proxy_configured: false,
      proxy_source: 'none',
      proxy_file: null,
      proxy_preview: null,
      webhook: {
        preset: 'feishu',
        url_configured: true,
        url_source: 'inline',
        url_file: null,
        url_preview: 'https://open.feishu.cn/...',
        bearer_token_configured: false,
        bearer_token_file: null,
        chat_id: null,
        card_url: null,
        header_names: []
      },
      wecom_app: null,
      command: null,
      email: null
    }]
  }
}
