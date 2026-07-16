import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import type { ComputedRef, Ref } from 'vue'

import { OpenApcApi } from '../api'

const TOKEN_STORAGE_KEY = 'openapc.token'
const API_BASE_STORAGE_KEY = 'openapc.apiBase'
const REMEMBER_KEY_STORAGE_KEY = 'openapc.rememberKey'

interface OpenApcConnectionContext {
  loading: Ref<boolean>
  pollIntervalSecs: ComputedRef<number>
  refreshAll: () => Promise<void>
  refreshLiveData: () => Promise<void>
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
  const client = computed(() => new OpenApcApi(token.value, apiBase.value))
  const refreshIntervalMs = computed(() => Math.max(5000, context.pollIntervalSecs.value * 1000))
  let refreshTimer: number | null = null
  let lastBrowserResumeRefreshAt = 0

  onMounted(() => {
    if (connected.value) {
      void context.refreshAll()
    }
    startAutoRefresh()
    window.addEventListener('focus', refreshAfterBrowserResume)
    window.addEventListener('pageshow', refreshAfterBrowserResume)
    document.addEventListener('visibilitychange', refreshAfterBrowserResume)
  })

  onBeforeUnmount(() => {
    window.removeEventListener('focus', refreshAfterBrowserResume)
    window.removeEventListener('pageshow', refreshAfterBrowserResume)
    document.removeEventListener('visibilitychange', refreshAfterBrowserResume)
    stopAutoRefresh()
  })

  watch([connected, autoRefresh, refreshIntervalMs], () => {
    sessionStorage.setItem('openapc.autoRefresh', autoRefresh.value ? 'true' : 'false')
    startAutoRefresh()
  })

  async function connect() {
    const nextToken = tokenDraft.value.trim()
    const nextBase = apiBaseDraft.value.trim().replace(/\/$/, '')
    if (!nextToken) {
      context.setError('Bearer token is required')
      return
    }

    token.value = nextToken
    apiBase.value = nextBase
    persistConnection(nextToken, nextBase)
    await context.refreshAll()
  }

  function disconnect() {
    token.value = ''
    tokenDraft.value = ''
    rememberKey.value = false
    clearStoredConnection()
    context.clearData()
    stopAutoRefresh()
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

  function startAutoRefresh() {
    stopAutoRefresh()
    if (!connected.value || !autoRefresh.value) {
      return
    }
    refreshTimer = window.setInterval(() => {
      if (!context.loading.value) {
        void context.refreshLiveData()
      }
    }, refreshIntervalMs.value)
  }

  function stopAutoRefresh() {
    if (refreshTimer == null) {
      return
    }
    window.clearInterval(refreshTimer)
    refreshTimer = null
  }

  function refreshAfterBrowserResume() {
    if (document.visibilityState === 'hidden') {
      return
    }
    if (!connected.value || !autoRefresh.value || context.loading.value) {
      return
    }
    const now = Date.now()
    if (now - lastBrowserResumeRefreshAt < 1000) {
      return
    }
    lastBrowserResumeRefreshAt = now
    void context.refreshLiveData()
  }

  return {
    tokenDraft,
    rememberKey,
    apiBase,
    apiBaseDraft,
    autoRefresh,
    connected,
    client,
    connect,
    disconnect
  }
}
