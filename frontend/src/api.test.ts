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
})

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' }
  })
}
