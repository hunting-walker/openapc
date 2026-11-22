export class ApiError extends Error {
  readonly status: number

  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

export class OpenApcApi {
  constructor(
    private readonly token: string,
    private readonly baseUrl = ''
  ) {}

  async get<T>(path: string): Promise<T> {
    return this.request<T>(path, { method: 'GET' })
  }

  async post<T>(path: string, body?: unknown): Promise<T> {
    return this.request<T>(path, {
      method: 'POST',
      body: body === undefined ? undefined : JSON.stringify(body)
    })
  }

  async put<T>(path: string, body: unknown): Promise<T> {
    return this.request<T>(path, {
      method: 'PUT',
      body: JSON.stringify(body)
    })
  }

  async delete<T>(path: string): Promise<T> {
    return this.request<T>(path, { method: 'DELETE' })
  }

  private async request<T>(path: string, init: RequestInit): Promise<T> {
    const response = await fetch(`${this.baseUrl}${path}`, {
      ...init,
      headers: {
        Authorization: `Bearer ${this.token}`,
        Accept: 'application/json',
        ...(init.body ? { 'Content-Type': 'application/json' } : {})
      }
    })

    if (!response.ok) {
      throw new ApiError(response.status, await responseMessage(response))
    }

    return parseJsonResponse<T>(response)
  }
}

async function parseJsonResponse<T>(response: Response): Promise<T> {
  const text = await response.text()
  if (!text.trim()) {
    return undefined as T
  }

  const contentType = response.headers.get('content-type') ?? ''
  if (!contentType.includes('application/json')) {
    throw new ApiError(response.status, unexpectedResponseMessage(contentType, text))
  }

  try {
    return JSON.parse(text) as T
  } catch {
    throw new ApiError(
      response.status,
      `API returned invalid JSON: ${summarizeText(text)}`
    )
  }
}

async function responseMessage(response: Response): Promise<string> {
  const fallback = `${response.status} ${response.statusText}`.trim()
  const contentType = response.headers.get('content-type') ?? ''
  if (!contentType.includes('application/json')) {
    const text = await response.text()
    return text ? `${fallback}: ${unexpectedResponseMessage(contentType, text)}` : fallback
  }

  const body = await response.json().catch(() => null) as { error?: string } | null
  return body?.error || fallback
}

function unexpectedResponseMessage(contentType: string, text: string): string {
  const normalizedType = contentType || 'unknown content type'
  if (/^\s*</.test(text)) {
    return `Expected API JSON but received HTML (${normalizedType}); check the OpenAPC server or reverse proxy /api/ configuration.`
  }

  return `Expected API JSON but received ${normalizedType}: ${summarizeText(text)}`
}

function summarizeText(value: string): string {
  const normalized = value.replace(/\s+/g, ' ').trim()
  return normalized.length > 160 ? `${normalized.slice(0, 157)}...` : normalized
}
