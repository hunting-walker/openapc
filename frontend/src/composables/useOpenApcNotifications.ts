import { computed, reactive, ref } from 'vue'
import type { ComputedRef, Ref } from 'vue'

import type { OpenApcApi } from '../api'
import type {
  NotifyChannelDetailResponse,
  NotifyChannelUpsertRequest,
  NotifyManagementResponse,
  NotifySettingsUpdateRequest,
  NotifyTestResponse
} from '../types/openapc'
import { errorMessage } from '../utils/openapc'

interface OpenApcNotificationsContext {
  client: ComputedRef<OpenApcApi>
  canWrite: ComputedRef<boolean>
  withPendingAction: <T>(key: string, fn: () => Promise<T>) => Promise<T>
  error: Ref<string>
  actionResult: Ref<string>
  refreshConfigSummary: () => Promise<void>
}

export function useOpenApcNotifications(context: OpenApcNotificationsContext) {
  const notifyConfig = ref<NotifyManagementResponse | null>(null)
  const notifyError = ref('')
  const notifyRefreshing = ref(false)
  const notifyDefaultsDraft = reactive({
    all: false,
    hostname: '',
    timeout_secs: '8' as string | number | null,
    cooldown_secs: '60' as string | number | null
  })

  const notifyChannels = computed<NotifyChannelDetailResponse[]>(() =>
    notifyConfig.value?.channels ?? []
  )

  function applyNotifyConfig(next: NotifyManagementResponse) {
    notifyConfig.value = next
    notifyDefaultsDraft.all = next.all
    notifyDefaultsDraft.hostname = next.hostname ?? ''
    notifyDefaultsDraft.timeout_secs = String(next.timeout_secs)
    notifyDefaultsDraft.cooldown_secs = String(next.cooldown_secs)
  }

  function clearNotifyConfig() {
    notifyConfig.value = null
    notifyError.value = ''
  }

  async function refreshNotifyConfig(options?: { manual?: boolean }) {
    if (options?.manual) {
      notifyRefreshing.value = true
    }
    try {
      const response = await context.client.value.get<NotifyManagementResponse>('/api/v1/notify/config')
      applyNotifyConfig(response)
      notifyError.value = ''
    } catch (err) {
      notifyError.value = errorMessage(err)
    } finally {
      if (options?.manual) {
        notifyRefreshing.value = false
      }
    }
  }

  async function saveNotifySettings(): Promise<boolean> {
    if (!context.canWrite.value) {
      return false
    }
    const timeoutText = String(notifyDefaultsDraft.timeout_secs ?? '').trim()
    const cooldownText = String(notifyDefaultsDraft.cooldown_secs ?? '').trim()
    const timeoutSecs = timeoutText ? Number(timeoutText) : Number.NaN
    const cooldownSecs = cooldownText ? Number(cooldownText) : Number.NaN
    if (!Number.isInteger(timeoutSecs) || timeoutSecs < 1) {
      context.error.value = 'Delivery timeout must be an integer of at least 1 second.'
      return false
    }
    if (!Number.isInteger(cooldownSecs) || cooldownSecs < 0) {
      context.error.value = 'Cooldown must be a non-negative integer.'
      return false
    }

    return context.withPendingAction('notify:defaults', async () => {
      context.actionResult.value = ''
      context.error.value = ''
      try {
        const payload: NotifySettingsUpdateRequest = {
          all: notifyDefaultsDraft.all,
          hostname: String(notifyDefaultsDraft.hostname ?? '').trim() || null,
          timeout_secs: timeoutSecs,
          cooldown_secs: cooldownSecs
        }
        const response = await context.client.value.put<NotifyManagementResponse>(
          '/api/v1/notify/settings',
          payload
        )
        applyNotifyConfig(response)
        context.actionResult.value = response.persisted
          ? 'Notification defaults saved.'
          : 'Notification defaults updated for this session.'
        await context.refreshConfigSummary()
        return true
      } catch (err) {
        context.error.value = errorMessage(err)
        return false
      }
    })
  }

  async function createNotifyChannel(payload: NotifyChannelUpsertRequest): Promise<boolean> {
    if (!context.canWrite.value) {
      return false
    }
    return context.withPendingAction('notify:save', async () => {
      context.actionResult.value = ''
      context.error.value = ''
      try {
        const response = await context.client.value.post<NotifyManagementResponse>(
          '/api/v1/notify/channels',
          payload
        )
        applyNotifyConfig(response)
        context.actionResult.value = `Notification channel ${payload.name ?? ''} added.`
        await context.refreshConfigSummary()
        return true
      } catch (err) {
        context.error.value = errorMessage(err)
        return false
      }
    })
  }

  async function updateNotifyChannel(
    name: string,
    payload: NotifyChannelUpsertRequest,
    actionKey = 'notify:save'
  ): Promise<boolean> {
    if (!context.canWrite.value) {
      return false
    }
    return context.withPendingAction(actionKey, async () => {
      context.actionResult.value = ''
      context.error.value = ''
      try {
        const response = await context.client.value.put<NotifyManagementResponse>(
          `/api/v1/notify/channels/${encodeURIComponent(name)}`,
          payload
        )
        applyNotifyConfig(response)
        context.actionResult.value = `Notification channel ${name} saved.`
        await context.refreshConfigSummary()
        return true
      } catch (err) {
        context.error.value = errorMessage(err)
        return false
      }
    })
  }

  async function toggleNotifyChannel(
    channel: NotifyChannelDetailResponse,
    enabled: boolean
  ): Promise<boolean> {
    if (!channel.editable || (channel.kind !== 'webhook' && channel.kind !== 'email')) {
      return false
    }
    const payload: NotifyChannelUpsertRequest = {
      kind: channel.kind,
      enabled,
      events: [...channel.events],
      timeout_secs: channel.timeout_secs,
      cooldown_secs: channel.cooldown_secs,
      ...(channel.kind === 'webhook' && channel.webhook
        ? {
            webhook: {
              preset: channel.webhook.preset,
              url_file: channel.webhook.url_file ?? undefined,
              bearer_token_file: channel.webhook.bearer_token_file ?? undefined,
              chat_id: channel.webhook.chat_id ?? undefined
            }
          }
        : {}),
      ...(channel.kind === 'email' && channel.email
        ? {
            email: {
              host: channel.email.host,
              port: channel.email.port,
              security: channel.email.security,
              username: channel.email.username ?? undefined,
              password_file: channel.email.password_file ?? undefined,
              from: channel.email.from,
              to: [...channel.email.to],
              subject_prefix: channel.email.subject_prefix ?? undefined
            }
          }
        : {})
    }
    return updateNotifyChannel(channel.name, payload, `notify:toggle:${channel.name}`)
  }

  async function deleteNotifyChannel(name: string): Promise<boolean> {
    if (!context.canWrite.value) {
      return false
    }
    return context.withPendingAction(`notify:delete:${name}`, async () => {
      context.actionResult.value = ''
      context.error.value = ''
      try {
        const response = await context.client.value.delete<NotifyManagementResponse>(
          `/api/v1/notify/channels/${encodeURIComponent(name)}`
        )
        applyNotifyConfig(response)
        context.actionResult.value = `Notification channel ${name} removed.`
        await context.refreshConfigSummary()
        return true
      } catch (err) {
        context.error.value = errorMessage(err)
        return false
      }
    })
  }

  async function sendTestNotification(channel?: string) {
    if (!context.canWrite.value) {
      return
    }
    const actionKey = channel ? `notify:test:${channel}` : 'notify:test-all'
    await context.withPendingAction(actionKey, async () => {
      context.actionResult.value = ''
      context.error.value = ''
      try {
        const response = await context.client.value.post<NotifyTestResponse>(
          '/api/v1/notify/test',
          channel ? { channel } : undefined
        )
        const failed = response.results.filter(result => !result.ok)
        if (failed.length === 0) {
          const names = response.results
            .map(result => `${result.name} (${result.duration_ms}ms)`)
            .join(', ')
          context.actionResult.value = `Test notification sent: ${names}`
        } else {
          const details = failed
            .map(result => `${result.name}: ${result.error ?? 'delivery failed'}`)
            .join('; ')
          context.error.value = `Notification test failed: ${details}`
        }
      } catch (err) {
        context.error.value = errorMessage(err)
      }
    })
  }

  return {
    notifyConfig,
    notifyError,
    notifyRefreshing,
    notifyDefaultsDraft,
    notifyChannels,
    clearNotifyConfig,
    refreshNotifyConfig,
    saveNotifySettings,
    createNotifyChannel,
    updateNotifyChannel,
    toggleNotifyChannel,
    deleteNotifyChannel,
    sendTestNotification
  }
}
