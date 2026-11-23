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
})

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' }
  })
}
