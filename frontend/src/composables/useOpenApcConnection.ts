import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import type { ComputedRef, Ref } from 'vue'

import { OpenApcApi } from '../api'

interface OpenApcConnectionContext {
  loading: Ref<boolean>
  pollIntervalSecs: ComputedRef<number>
  refreshAll: () => Promise<void>
  refreshLiveData: () => Promise<void>
  clearData: () => void
  setError: (message: string) => void
}

export function useOpenApcConnection(context: OpenApcConnectionContext) {
  const token = ref(sessionStorage.getItem('openapc.token') ?? '')
  const tokenDraft = ref(token.value)
  const apiBase = ref(sessionStorage.getItem('openapc.apiBase') ?? '')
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
    sessionStorage.setItem('openapc.token', nextToken)
    sessionStorage.setItem('openapc.apiBase', nextBase)
    await context.refreshAll()
  }

  function disconnect() {
    token.value = ''
    tokenDraft.value = ''
    sessionStorage.removeItem('openapc.token')
    context.clearData()
    stopAutoRefresh()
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
    apiBase,
    apiBaseDraft,
    autoRefresh,
    connected,
    client,
    connect,
    disconnect
  }
}
