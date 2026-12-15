import { afterEach, describe, expect, it, vi } from 'vitest'

import { ApiError, OpenApcApi } from './api'

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('OpenApcApi', () => {
  it('sends the bearer token and parses JSON responses', async () => {
    const fetchMock = vi.fn().mockResolvedValue(jsonResponse({ status: 'healthy' }))
    vi.stubGlobal('fetch', fetchMock)

    const response = await new OpenApcApi('secret').get<{ status: string }>('/api/v1/health')

    expect(response.status).toBe('healthy')
    expect(fetchMock).toHaveBeenCalledWith('/api/v1/health', expect.objectContaining({
      method: 'GET',
      headers: expect.objectContaining({ Authorization: 'Bearer secret' })
    }))
  })

  it('reports an actionable error when an HTML response is returned for API requests', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response('<html>not the API</html>', {
      status: 200,
      headers: { 'Content-Type': 'text/html' }
    })))

    await expect(new OpenApcApi('secret').get('/api/v1/health')).rejects.toMatchObject({
      message: expect.stringContaining('check the OpenAPC server or reverse proxy /api/ configuration')
    })
  })

  it('preserves API status and JSON error messages', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(jsonResponse(
      { error: 'missing or invalid bearer token' },
      401
    )))

    const request = new OpenApcApi('bad').get('/api/v1/health')
    await expect(request).rejects.toBeInstanceOf(ApiError)
    await expect(request).rejects.toMatchObject({
      status: 401,
      message: 'missing or invalid bearer token'
    })
  })

  it('streams SSE events with bearer auth and handles chunked CRLF and comments', async () => {
    const encoder = new TextEncoder()
    const chunks = [
      ': keep-alive\r\n\r\nevent: snapshot\r\n',
      'data: {"battery":95,',
      '"load":12}\r\n\r\nevent: config\ndata: {"poll":5}\n\n'
    ]
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        for (const chunk of chunks) {
          controller.enqueue(encoder.encode(chunk))
        }
        controller.close()
      }
    })
    const fetchMock = vi.fn().mockResolvedValue(new Response(body, {
      status: 200,
      headers: { 'Content-Type': 'text/event-stream; charset=utf-8' }
    }))
    vi.stubGlobal('fetch', fetchMock)

    const events: Array<{ event: string, data: string }> = []
    let opened = false
    const controller = new AbortController()
    await new OpenApcApi('secret').stream('/api/v1/stream', {
      signal: controller.signal,
      onOpen: () => {
        opened = true
      },
      onEvent: (event, data) => {
        events.push({ event, data })
      }
    })

    expect(opened).toBe(true)
    expect(fetchMock).toHaveBeenCalledWith('/api/v1/stream', expect.objectContaining({
      method: 'GET',
      cache: 'no-store',
      signal: controller.signal,
      headers: expect.objectContaining({
        Authorization: 'Bearer secret',
        Accept: 'text/event-stream'
      })
    }))
    expect(events).toEqual([
      { event: 'snapshot', data: '{"battery":95,"load":12}' },
      { event: 'config', data: '{"poll":5}' }
    ])
  })

  it('notifies onActivity on keep-alive chunks and invokes onUnauthorized on 401', async () => {
    const encoder = new TextEncoder()
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(encoder.encode(': keep-alive\r\n\r\n'))
        controller.close()
      }
    })
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response(body, {
      status: 200,
      headers: { 'Content-Type': 'text/event-stream' }
    })))

    let activityCount = 0
    await new OpenApcApi('secret').stream('/api/v1/stream', {
      signal: new AbortController().signal,
      onActivity: () => {
        activityCount += 1
      },
      onEvent: () => {}
    })
    expect(activityCount).toBeGreaterThanOrEqual(1)

    const onUnauthorized = vi.fn()
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(jsonResponse(
      { error: 'token expired' },
      401
    )))

    await expect(new OpenApcApi('expired', '', { onUnauthorized }).get('/api/v1/health')).rejects.toMatchObject({
      status: 401,
      message: 'token expired'
    })
    expect(onUnauthorized).toHaveBeenCalledWith('token expired')
  })

  it('aborts and rejects slow JSON requests when timeoutMs elapses', async () => {
    vi.useFakeTimers()
    try {
      vi.stubGlobal('fetch', vi.fn().mockImplementation((_input: RequestInfo | URL, init?: RequestInit) => {
        return new Promise<Response>((_resolve, reject) => {
          init?.signal?.addEventListener('abort', () => {
            reject(new DOMException('Aborted', 'AbortError'))
          })
        })
      }))

      const request = new OpenApcApi('secret', '', { timeoutMs: 250 }).get('/api/v1/health')
      const assertion = expect(request).rejects.toThrow(/timed out/i)
      await vi.advanceTimersByTimeAsync(250)
      await assertion
    } finally {
      vi.useRealTimers()
    }
  })

  it('rejects non-SSE and unauthorized stream responses with ApiError', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(jsonResponse(
      { error: 'missing or invalid bearer token' },
      401
    )))

    await expect(new OpenApcApi('bad').stream('/api/v1/stream', {
      signal: new AbortController().signal,
      onEvent: () => {}
    })).rejects.toMatchObject({
      status: 401,
      message: 'missing or invalid bearer token'
    })

    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(jsonResponse({ ok: true }, 200)))

    await expect(new OpenApcApi('secret').stream('/api/v1/stream', {
      signal: new AbortController().signal,
      onEvent: () => {}
    })).rejects.toMatchObject({
      status: 200,
      message: expect.stringContaining('Expected text/event-stream')
    })
  })

  it('times out stalled response body reads and stops SSE line dispatch after abort', async () => {
    vi.useFakeTimers()
    try {
      vi.stubGlobal('fetch', vi.fn().mockImplementation((_input: RequestInfo | URL, init?: RequestInit) => {
        const stalledBody = new ReadableStream<Uint8Array>({
          start(controller) {
            init?.signal?.addEventListener('abort', () => {
              controller.error(new DOMException('Aborted', 'AbortError'))
            })
          }
        })
        return Promise.resolve(new Response(stalledBody, {
          status: 200,
          headers: { 'Content-Type': 'application/json' }
        }))
      }))

      const req = new OpenApcApi('secret', '', { timeoutMs: 250 }).get('/api/v1/health')
      const assertion = expect(req).rejects.toThrow(/timed out/i)
      await vi.advanceTimersByTimeAsync(250)
      await assertion
    } finally {
      vi.useRealTimers()
    }

    const encoder = new TextEncoder()
    const abortController = new AbortController()
    const events: string[] = []
    const chunkedBody = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(encoder.encode('event: one\ndata: first\n\nevent: two\ndata: second\n\n'))
        controller.close()
      }
    })
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response(chunkedBody, {
      status: 200,
      headers: { 'Content-Type': 'text/event-stream' }
    })))

    await expect(new OpenApcApi('secret').stream('/api/v1/stream', {
      signal: abortController.signal,
      onEvent: (event) => {
        events.push(event)
        abortController.abort()
      }
    })).rejects.toThrow(/aborted/i)
    expect(events).toEqual(['one'])
  })
})

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' }
  })
}
