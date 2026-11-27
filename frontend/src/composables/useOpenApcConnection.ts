import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import type { ComputedRef, Ref } from 'vue'

import { ApiError, OpenApcApi } from '../api'
import type {
  LiveTransport,
  StreamConfigPayload,
  StreamEventsPayload,
  StreamHealthPayload,
  StreamSnapshotPayload
} from '../types/openapc'

const TOKEN_STORAGE_KEY = 'openapc.token'
const API_BASE_STORAGE_KEY = 'openapc.apiBase'
const REMEMBER_KEY_STORAGE_KEY = 'openapc.rememberKey'
const SSE_MAX_BACKOFF_MS = 30_000
const SSE_BASE_BACKOFF_MS = 1000
const SSE_INACTIVITY_TIMEOUT_MS = 55_000

interface OpenApcConnectionContext {
  connecting: Ref<boolean>
  liveRefreshing: Ref<boolean>
  pollIntervalSecs: ComputedRef<number>
  refreshAll: () => Promise<void>
  refreshLiveData: (options?: { includeEvents?: boolean }) => Promise<void>
  onStreamSnapshot: (payload: StreamSnapshotPayload) => void
  onStreamHealth: (payload: StreamHealthPayload) => void
  onStreamEvent: (payload: StreamEventsPayload) => void
  onStreamConfig: (payload: StreamConfigPayload) => void
  onStreamResync: () => void
  onBrowserResume?: () => void
  clearData: () => void
  setError: (message: string) => void
}

export function useOpenApcConnection(context: OpenApcConnectionContext) {
  const rememberKey = ref(localStorage.getItem(REMEMBER_KEY_STORAGE_KEY) === 'true')
  const credentialStorage = rememberKey.value ? localStorage : sessionStorage
  const token = ref(credentialStorage.getItem(TOKEN_STORAGE_KEY) ?? '')
  const tokenDraft = ref(token.value)
  const apiBase = ref(credentialStorage.getItem(API_BASE_STORAGE_KEY) ?? '')
  const apiBaseDraft = ref(apiBase.value)
  const autoRefresh = ref(sessionStorage.getItem('openapc.autoRefresh') !== 'false')
  const connected = computed(() => token.value.trim().length > 0)
  const liveTransport = ref<LiveTransport>('idle')

  let refreshTimer: number | null = null
  let sseAbortController: AbortController | null = null
  let sseReconnectTimer: number | null = null
  let sseWatchdogTimer: number | null = null
  let sseRetryAttempt = 0
  let sseUnsupported = false
  let hasEverConnectedSse = false
  let lastStreamActivityAt = 0
  let lastBrowserResumeRefreshAt = 0
  let initialLoading = false
  let unmounted = false

  function disconnect() {
    token.value = ''
    tokenDraft.value = ''
    rememberKey.value = false
    clearStoredConnection()
    context.clearData()
    sseUnsupported = false
    hasEverConnectedSse = false
    sseRetryAttempt = 0
    stopLiveUpdates()
    liveTransport.value = 'idle'
  }

  const client = computed(() => {
    const currentToken = token.value
    const currentBase = apiBase.value
    return new OpenApcApi(currentToken, currentBase, {
      onUnauthorized: (message) => {
        if (token.value === currentToken && apiBase.value === currentBase && connected.value) {
          context.setError(message)
          disconnect()
        }
      }
    })
  })
  const refreshIntervalMs = computed(() => Math.max(5000, context.pollIntervalSecs.value * 1000))

  onMounted(() => {
    if (connected.value) {
      initialLoading = true
      void context.refreshAll().finally(() => {
        initialLoading = false
        if (!unmounted && connected.value) {
          startLiveUpdates()
        }
      })
    } else {
      startLiveUpdates()
    }
    window.addEventListener('focus', refreshAfterBrowserResume)
    window.addEventListener('pageshow', refreshAfterBrowserResume)
    document.addEventListener('visibilitychange', refreshAfterBrowserResume)
  })

  onBeforeUnmount(() => {
    unmounted = true
    window.removeEventListener('focus', refreshAfterBrowserResume)
    window.removeEventListener('pageshow', refreshAfterBrowserResume)
    document.removeEventListener('visibilitychange', refreshAfterBrowserResume)
    stopLiveUpdates()
  })

  watch([connected, autoRefresh, client], ([nextConnected, , nextClient], [prevConnected, , prevClient]) => {
    sessionStorage.setItem('openapc.autoRefresh', autoRefresh.value ? 'true' : 'false')
    if (nextConnected !== prevConnected || nextClient !== prevClient) {
      sseUnsupported = false
      hasEverConnectedSse = false
      sseRetryAttempt = 0
    }
    startLiveUpdates()
  })

  watch(refreshIntervalMs, () => {
    if (connected.value && autoRefresh.value && liveTransport.value === 'polling') {
      stopPolling()
      startPolling()
    }
  })

  async function connect() {
    const nextToken = tokenDraft.value.trim()
    const nextBase = apiBaseDraft.value.trim().replace(/\/$/, '')
    if (!nextToken) {
      context.setError('Bearer token is required')
      return
    }

    context.connecting.value = true
    sseUnsupported = false
    hasEverConnectedSse = false
    sseRetryAttempt = 0
    try {
      token.value = nextToken
      apiBase.value = nextBase
      persistConnection(nextToken, nextBase)
      await context.refreshAll()
    } finally {
      context.connecting.value = false
      if (!unmounted && connected.value) {
        startLiveUpdates()
      }
    }
  }

  function persistConnection(nextToken: string, nextBase: string) {
    clearStoredConnection()
    const storage = rememberKey.value ? localStorage : sessionStorage
    storage.setItem(TOKEN_STORAGE_KEY, nextToken)
    storage.setItem(API_BASE_STORAGE_KEY, nextBase)
    if (rememberKey.value) {
      localStorage.setItem(REMEMBER_KEY_STORAGE_KEY, 'true')
    }
  }

  function clearStoredConnection() {
    sessionStorage.removeItem(TOKEN_STORAGE_KEY)
    sessionStorage.removeItem(API_BASE_STORAGE_KEY)
    localStorage.removeItem(TOKEN_STORAGE_KEY)
    localStorage.removeItem(API_BASE_STORAGE_KEY)
    localStorage.removeItem(REMEMBER_KEY_STORAGE_KEY)
  }

  function startLiveUpdates() {
    stopLiveUpdates()
    if (unmounted || context.connecting.value || initialLoading) {
      return
    }
    if (!connected.value) {
      liveTransport.value = 'idle'
      return
    }
    if (!autoRefresh.value) {
      liveTransport.value = 'paused'
      return
    }
    liveTransport.value = 'polling'
    startPolling()
    if (!sseUnsupported) {
      void openSseLoop()
    }
  }

  function stopLiveUpdates() {
    stopSse()
    stopPolling()
  }

  function startPolling() {
    if (!connected.value || !autoRefresh.value || liveTransport.value === 'sse') {
      stopPolling()
      return
    }
    if (refreshTimer != null) {
      return
    }
    refreshTimer = window.setInterval(() => {
      if (
        document.visibilityState === 'hidden'
        || context.liveRefreshing.value
        || liveTransport.value === 'sse'
      ) {
        return
      }
      void context.refreshLiveData({ includeEvents: true })
    }, refreshIntervalMs.value)
  }

  function stopPolling() {
    if (refreshTimer == null) {
      return
    }
    window.clearInterval(refreshTimer)
    refreshTimer = null
  }

  function clearSseWatchdog() {
    if (sseWatchdogTimer != null) {
      window.clearTimeout(sseWatchdogTimer)
      sseWatchdogTimer = null
    }
  }

  function stopSse() {
    clearSseWatchdog()
    if (sseReconnectTimer != null) {
      window.clearTimeout(sseReconnectTimer)
      sseReconnectTimer = null
    }
    if (sseAbortController != null) {
      sseAbortController.abort()
      sseAbortController = null
    }
  }

  async function openSseLoop() {
    stopSse()
    if (!connected.value || !autoRefresh.value || sseUnsupported) {
      return
    }

    const controller = new AbortController()
    sseAbortController = controller
    const streamClient = client.value
    let watchdogTimedOut = false

    const resetWatchdog = () => {
      if (sseAbortController !== controller || controller.signal.aborted) {
        return
      }
      clearSseWatchdog()
      sseWatchdogTimer = window.setTimeout(() => {
        sseWatchdogTimer = null
        if (sseAbortController === controller && !controller.signal.aborted) {
          watchdogTimedOut = true
          controller.abort()
        }
      }, SSE_INACTIVITY_TIMEOUT_MS)
    }

    try {
      await streamClient.stream('/api/v1/stream', {
        signal: controller.signal,
        onOpen: () => {
          if (controller.signal.aborted) {
            return
          }
          const wasReconnect = hasEverConnectedSse
          hasEverConnectedSse = true
          sseRetryAttempt = 0
          lastStreamActivityAt = Date.now()
          resetWatchdog()
          liveTransport.value = 'sse'
          stopPolling()
          if (wasReconnect) {
            void context.refreshLiveData({ includeEvents: true })
          }
        },
        onActivity: () => {
          lastStreamActivityAt = Date.now()
          resetWatchdog()
        },
        onEvent: (event, data) => {
          lastStreamActivityAt = Date.now()
          resetWatchdog()
          dispatchStreamEvent(event, data)
        }
      })

      if (!controller.signal.aborted && connected.value && autoRefresh.value) {
        scheduleSseReconnect()
      }
    } catch (err) {
      if (watchdogTimedOut && !unmounted && connected.value && autoRefresh.value) {
        scheduleSseReconnect()
        return
      }
      if (controller.signal.aborted || !connected.value || !autoRefresh.value) {
        return
      }
      if (err instanceof ApiError && err.status === 401) {
        context.setError(err.message)
        disconnect()
        return
      }
      if (isSseUnsupportedError(err)) {
        sseUnsupported = true
        liveTransport.value = 'polling'
        startPolling()
        return
      }
      scheduleSseReconnect()
    } finally {
      if (sseAbortController === controller) {
        clearSseWatchdog()
      }
    }
  }

  function scheduleSseReconnect() {
    if (!connected.value || !autoRefresh.value || sseUnsupported) {
      return
    }
    liveTransport.value = 'polling'
    startPolling()

    if (sseReconnectTimer != null) {
      window.clearTimeout(sseReconnectTimer)
    }
    const delayMs = Math.min(SSE_MAX_BACKOFF_MS, SSE_BASE_BACKOFF_MS * (2 ** sseRetryAttempt))
    sseRetryAttempt = Math.min(sseRetryAttempt + 1, 5)
    sseReconnectTimer = window.setTimeout(() => {
      sseReconnectTimer = null
      void openSseLoop()
    }, delayMs)
  }

  function dispatchStreamEvent(event: string, rawData: string) {
    if (!rawData) {
      if (event === 'resync') {
        context.onStreamResync()
      }
      return
    }

    let parsed: unknown
    try {
      parsed = JSON.parse(rawData)
    } catch {
      return
    }

    switch (event) {
      case 'snapshot':
        context.onStreamSnapshot(parsed as StreamSnapshotPayload)
        break
      case 'health':
        context.onStreamHealth(parsed as StreamHealthPayload)
        break
      case 'events':
        context.onStreamEvent(parsed as StreamEventsPayload)
        break
      case 'config':
        context.onStreamConfig(parsed as StreamConfigPayload)
        break
      case 'resync':
        context.onStreamResync()
        break
    }
  }

  function refreshAfterBrowserResume() {
    if (document.visibilityState === 'hidden') {
      return
    }
    if (!connected.value || !autoRefresh.value) {
      return
    }
    const now = Date.now()
    if (now - lastBrowserResumeRefreshAt < 1000) {
      return
    }
    lastBrowserResumeRefreshAt = now
    context.onBrowserResume?.()

    if (liveTransport.value === 'sse') {
      const inactiveMs = now - lastStreamActivityAt
      if (inactiveMs > SSE_INACTIVITY_TIMEOUT_MS) {
        if (!context.liveRefreshing.value) {
          void context.refreshLiveData({ includeEvents: true })
        }
        void openSseLoop()
        return
      }
      if (inactiveMs > refreshIntervalMs.value * 2 && !context.liveRefreshing.value) {
        void context.refreshLiveData({ includeEvents: true })
      }
      return
    }

    if (!context.liveRefreshing.value) {
      void context.refreshLiveData({ includeEvents: true })
    }
    if (!sseUnsupported && sseReconnectTimer != null) {
      window.clearTimeout(sseReconnectTimer)
      sseReconnectTimer = null
      void openSseLoop()
    }
  }

  return {
    tokenDraft,
    rememberKey,
    apiBase,
    apiBaseDraft,
    autoRefresh,
    connected,
    client,
    liveTransport,
    connect,
    disconnect
  }
}

function isSseUnsupportedError(err: unknown): boolean {
  if (!(err instanceof ApiError)) {
    return false
  }
  return err.status === 404
    || err.status === 405
    || err.status === 501
    || err.message.includes('text/event-stream')
}
