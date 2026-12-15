const DEFAULT_REQUEST_TIMEOUT_MS = 15_000

export class ApiError extends Error {
  readonly status: number

  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

export interface OpenApcApiOptions {
  onUnauthorized?: (message: string) => void
  timeoutMs?: number
}

export interface EventStreamHandlers {
  signal: AbortSignal
  onOpen?: () => void
  onActivity?: () => void
  onEvent: (event: string, data: string) => void
}

export class OpenApcApi {
  constructor(
    private readonly token: string,
    private readonly baseUrl = '',
    private readonly options: OpenApcApiOptions = {}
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

  async stream(path: string, handlers: EventStreamHandlers): Promise<void> {
    const response = await fetch(`${this.baseUrl}${path}`, {
      method: 'GET',
      cache: 'no-store',
      signal: handlers.signal,
      headers: {
        Authorization: `Bearer ${this.token}`,
        Accept: 'text/event-stream'
      }
    })

    if (!response.ok) {
      const message = await responseMessage(response)
      if (response.status === 401) {
        this.options.onUnauthorized?.(message)
      }
      throw new ApiError(response.status, message)
    }

    const contentType = (response.headers.get('content-type') ?? '').toLowerCase()
    if (!contentType.includes('text/event-stream')) {
      throw new ApiError(
        response.status,
        `Expected text/event-stream but received ${contentType || 'unknown content type'}`
      )
    }

    if (!response.body) {
      throw new Error('SSE response body is not readable')
    }

    handlers.onOpen?.()

    const reader = response.body.getReader()
    const abortReader = () => {
      void reader.cancel().catch(() => {})
    }
    if (handlers.signal.aborted) {
      abortReader()
    } else {
      handlers.signal.addEventListener('abort', abortReader, { once: true })
    }
    const decoder = new TextDecoder('utf-8')
    let buffer = ''
    let eventName = ''
    let dataLines: string[] = []

    const dispatchFrame = () => {
      if (dataLines.length === 0) {
        eventName = ''
        return
      }
      const event = eventName || 'message'
      const data = dataLines.join('\n')
      eventName = ''
      dataLines = []
      handlers.onEvent(event, data)
    }

    const processLine = (rawLine: string) => {
      const line = rawLine.endsWith('\r') ? rawLine.slice(0, -1) : rawLine
      if (line === '') {
        dispatchFrame()
        return
      }
      if (line.startsWith(':')) {
        return
      }
      const colonIndex = line.indexOf(':')
      const field = colonIndex === -1 ? line : line.slice(0, colonIndex)
      let value = colonIndex === -1 ? '' : line.slice(colonIndex + 1)
      if (value.startsWith(' ')) {
        value = value.slice(1)
      }
      if (field === 'event') {
        eventName = value
      } else if (field === 'data') {
        dataLines.push(value)
      }
    }

    let streamDone = false
    try {
      while (!handlers.signal.aborted) {
        const { done, value } = await reader.read()
        if (done) {
          streamDone = true
          break
        }
        if (value && value.byteLength > 0) {
          handlers.onActivity?.()
        }
        buffer += decoder.decode(value, { stream: true })
        let newlineIndex = buffer.indexOf('\n')
        while (newlineIndex !== -1) {
          if (handlers.signal.aborted) {
            break
          }
          const line = buffer.slice(0, newlineIndex)
          buffer = buffer.slice(newlineIndex + 1)
          processLine(line)
          newlineIndex = buffer.indexOf('\n')
        }
      }

      if (handlers.signal.aborted) {
        throw handlers.signal.reason ?? new DOMException('Aborted', 'AbortError')
      }

      buffer += decoder.decode()
      if (buffer.length > 0) {
        for (const line of buffer.split('\n')) {
          processLine(line)
        }
      }
      dispatchFrame()
    } finally {
      handlers.signal.removeEventListener('abort', abortReader)
      if (!streamDone) {
        void reader.cancel().catch(() => {})
      }
      reader.releaseLock()
    }
  }

  private async request<T>(path: string, init: RequestInit): Promise<T> {
    const timeoutMs = this.options.timeoutMs ?? DEFAULT_REQUEST_TIMEOUT_MS
    const controller = new AbortController()
    let timedOut = false
    const timeoutId = timeoutMs > 0
      ? globalThis.setTimeout(() => {
          timedOut = true
          controller.abort()
        }, timeoutMs)
      : null

    try {
      const response = await fetch(`${this.baseUrl}${path}`, {
        ...init,
        signal: controller.signal,
        headers: {
          Authorization: `Bearer ${this.token}`,
          Accept: 'application/json',
          ...(init.body ? { 'Content-Type': 'application/json' } : {})
        }
      })

      if (!response.ok) {
        const message = await responseMessage(response)
        if (response.status === 401) {
          this.options.onUnauthorized?.(message)
        }
        throw new ApiError(response.status, message)
      }

      return await parseJsonResponse<T>(response)
    } catch (err) {
      if (timedOut) {
        throw new Error(`Request timed out after ${Math.round(timeoutMs / 1000)}s`)
      }
      throw err
    } finally {
      if (timeoutId != null) {
        globalThis.clearTimeout(timeoutId)
      }
    }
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
