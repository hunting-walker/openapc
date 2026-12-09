<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import { useOpenApc } from '../../composables/useOpenApc'
import type {
  NotifyChannelDetailResponse,
  NotifyChannelUpsertRequest
} from '../../types/openapc'
import { parseOptionalInt } from '../../utils/openapc'

const {
  notifyRefreshing,
  isActionPending,
  error,
  actionResult,
  notifyConfig,
  notifyError,
  notifyDefaultsDraft,
  notifyChannels,
  canWrite,
  eventKindLabel,
  refreshNotifyConfig,
  saveNotifySettings,
  createNotifyChannel,
  updateNotifyChannel,
  toggleNotifyChannel,
  deleteNotifyChannel,
  sendTestNotification
} = useOpenApc()

const channelModalOpen = ref(false)
const deleteModalOpen = ref(false)
const editingChannelName = ref<string | null>(null)
const pendingDeleteName = ref<string | null>(null)
const formValidationError = ref('')

const channelForm = reactive({
  name: '',
  kind: 'webhook' as 'webhook' | 'wecom_app' | 'email',
  enabled: true,
  events: [] as string[],
  timeout_secs: '' as string | number | undefined,
  cooldown_secs: '' as string | number | undefined,
  preset: 'feishu',
  url_source: 'none' as 'inline' | 'file' | 'none',
  url: '',
  url_file: '',
  url_configured: false,
  bearer_token: '',
  bearer_token_file: '',
  bearer_token_configured: false,
  clear_bearer_token: false,
  chat_id: '',
  card_url: '',
  corpid: '',
  corpsecret: '',
  corpsecret_source: 'none' as 'inline' | 'file' | 'none',
  corpsecret_file: '',
  corpsecret_configured: false,
  clear_corpsecret: false,
  agentid: '' as string | number | undefined,
  msgtype: 'text',
  touser: '',
  toparty: '',
  totag: '',
  safe: false,
  enable_duplicate_check: false,
  duplicate_check_interval: '' as string | number | undefined,
  api_base_url: '',
  host: '',
  port: '' as string | number | undefined,
  security: 'starttls',
  username: '',
  password: '',
  password_file: '',
  password_configured: false,
  clear_password: false,
  from: '',
  to: '',
  subject_prefix: ''
})

const presetLabels: Record<string, string> = {
  generic: 'Generic JSON',
  feishu: 'Feishu / Lark',
  bark: 'Bark',
  ntfy: 'ntfy',
  gotify: 'Gotify',
  wecom: 'WeCom (Text)',
  wecom_markdown: 'WeCom (Markdown)',
  wecom_markdown_v2: 'WeCom (Markdown v2)',
  wecom_news: 'WeCom (News Card)',
  wecom_template_card: 'WeCom (Template Card)',
  dingtalk: 'DingTalk',
  discord: 'Discord',
  slack: 'Slack',
  telegram: 'Telegram'
}

const wecomAppMsgTypeLabels: Record<string, string> = {
  text: 'Text (WeCom & WeChat compatible)',
  textcard: 'Text Card (WeCom & WeChat compatible)',
  markdown: 'Markdown (WeCom client only)',
  news: 'News Card (WeCom & WeChat compatible)',
  template_card: 'Template Card (WeCom client only)'
}

const securityLabels: Record<string, string> = {
  starttls: 'STARTTLS (587)',
  tls: 'TLS / SMTPS (465)',
  none: 'Plain (25)'
}

const channelKindItems = [
  { label: 'Webhook', value: 'webhook' },
  { label: 'WeCom App', value: 'wecom_app' },
  { label: 'SMTP Email', value: 'email' }
]

const presetItems = computed(() =>
  (notifyConfig.value?.webhook_presets ?? Object.keys(presetLabels)).map(value => ({
    label: presetLabels[value] ?? value,
    value
  }))
)

const wecomAppMsgTypeItems = computed(() =>
  (notifyConfig.value?.wecom_app_msgtypes ?? Object.keys(wecomAppMsgTypeLabels)).map(value => ({
    label: wecomAppMsgTypeLabels[value] ?? value,
    value
  }))
)

const showWebhookCardUrl = computed(() =>
  channelForm.preset === 'wecom_news' || channelForm.preset === 'wecom_template_card'
)

const showWeComAppCardUrl = computed(() =>
  channelForm.msgtype === 'textcard'
  || channelForm.msgtype === 'news'
  || channelForm.msgtype === 'template_card'
)

const isWeComPreset = computed(() => channelForm.preset.startsWith('wecom'))

const securityItems = computed(() =>
  (notifyConfig.value?.email_securities ?? Object.keys(securityLabels)).map(value => ({
    label: securityLabels[value] ?? value,
    value
  }))
)

const availableEvents = computed(() =>
  notifyConfig.value?.available_events ?? [
    'online',
    'on_battery',
    'low_battery',
    'runtime_low',
    'output_load_high',
    'communication_lost',
    'device_conflict',
    'shutdown_scheduled',
    'shutdown_started'
  ]
)

const defaultEvents = computed(() =>
  notifyConfig.value?.default_events ?? [
    'online',
    'on_battery',
    'low_battery',
    'runtime_low',
    'output_load_high',
    'communication_lost',
    'shutdown_scheduled',
    'shutdown_started'
  ]
)

const hasEnabledChannel = computed(() =>
  notifyChannels.value.some(channel => channel.enabled)
)

const isEditing = computed(() => editingChannelName.value !== null)
const notifyConfigFileLabel = computed(() => notifyConfig.value?.config_file ?? 'openapc.toml')

onMounted(() => {
  if (!notifyConfig.value) {
    void refreshNotifyConfig()
  }
})

function channelDescription(channel: NotifyChannelDetailResponse): string {
  return `${channel.detail} · ${channel.events.length} events · ${channel.effective_cooldown_secs}s cooldown`
}

function resetForm() {
  formValidationError.value = ''
  editingChannelName.value = null
  channelForm.name = ''
  channelForm.kind = 'webhook'
  channelForm.enabled = true
  channelForm.events = [...defaultEvents.value]
  channelForm.timeout_secs = ''
  channelForm.cooldown_secs = ''
  channelForm.preset = 'feishu'
  channelForm.url_source = 'none'
  channelForm.url = ''
  channelForm.url_file = ''
  channelForm.url_configured = false
  channelForm.bearer_token = ''
  channelForm.bearer_token_file = ''
  channelForm.bearer_token_configured = false
  channelForm.clear_bearer_token = false
  channelForm.chat_id = ''
  channelForm.card_url = ''
  channelForm.corpid = ''
  channelForm.corpsecret = ''
  channelForm.corpsecret_source = 'none'
  channelForm.corpsecret_file = ''
  channelForm.corpsecret_configured = false
  channelForm.clear_corpsecret = false
  channelForm.agentid = ''
  channelForm.msgtype = 'text'
  channelForm.touser = ''
  channelForm.toparty = ''
  channelForm.totag = ''
  channelForm.safe = false
  channelForm.enable_duplicate_check = false
  channelForm.duplicate_check_interval = ''
  channelForm.api_base_url = ''
  channelForm.host = ''
  channelForm.port = ''
  channelForm.security = 'starttls'
  channelForm.username = ''
  channelForm.password = ''
  channelForm.password_file = ''
  channelForm.password_configured = false
  channelForm.clear_password = false
  channelForm.from = ''
  channelForm.to = ''
  channelForm.subject_prefix = ''
}

function openCreateModal() {
  resetForm()
  channelModalOpen.value = true
}

function openEditModal(channel: NotifyChannelDetailResponse) {
  if (
    !channel.editable
    || (channel.kind !== 'webhook' && channel.kind !== 'wecom_app' && channel.kind !== 'email')
  ) {
    return
  }
  resetForm()
  editingChannelName.value = channel.name
  channelForm.name = channel.name
  channelForm.kind = channel.kind
  channelForm.enabled = channel.enabled
  channelForm.events = [...channel.events]
  channelForm.timeout_secs = channel.timeout_secs != null ? String(channel.timeout_secs) : ''
  channelForm.cooldown_secs = channel.cooldown_secs != null ? String(channel.cooldown_secs) : ''

  if (channel.kind === 'webhook' && channel.webhook) {
    channelForm.preset = channel.webhook.preset
    channelForm.url_source = channel.webhook.url_source
    channelForm.url_file = channel.webhook.url_file ?? ''
    channelForm.url_configured = channel.webhook.url_configured
    channelForm.bearer_token_file = channel.webhook.bearer_token_file ?? ''
    channelForm.bearer_token_configured = channel.webhook.bearer_token_configured
    channelForm.chat_id = channel.webhook.chat_id ?? ''
    channelForm.card_url = channel.webhook.card_url ?? ''
  }

  if (channel.kind === 'wecom_app' && channel.wecom_app) {
    channelForm.corpid = channel.wecom_app.corpid
    channelForm.corpsecret_source = channel.wecom_app.corpsecret_source
    channelForm.corpsecret_file = channel.wecom_app.corpsecret_file ?? ''
    channelForm.corpsecret_configured = channel.wecom_app.corpsecret_configured
    channelForm.agentid = String(channel.wecom_app.agentid)
    channelForm.msgtype = channel.wecom_app.msgtype
    channelForm.touser = channel.wecom_app.touser ?? ''
    channelForm.toparty = channel.wecom_app.toparty ?? ''
    channelForm.totag = channel.wecom_app.totag ?? ''
    channelForm.safe = channel.wecom_app.safe
    channelForm.enable_duplicate_check = channel.wecom_app.enable_duplicate_check
    channelForm.duplicate_check_interval = channel.wecom_app.duplicate_check_interval != null
      ? String(channel.wecom_app.duplicate_check_interval)
      : ''
    channelForm.card_url = channel.wecom_app.card_url ?? ''
    channelForm.api_base_url = channel.wecom_app.api_base_url ?? ''
  }

  if (channel.kind === 'email' && channel.email) {
    channelForm.host = channel.email.host
    channelForm.port = channel.email.port != null ? String(channel.email.port) : ''
    channelForm.security = channel.email.security
    channelForm.username = channel.email.username ?? ''
    channelForm.password_file = channel.email.password_file ?? ''
    channelForm.password_configured = channel.email.password_configured
    channelForm.from = channel.email.from
    channelForm.to = channel.email.to.join(', ')
    channelForm.subject_prefix = channel.email.subject_prefix ?? ''
  }

  channelModalOpen.value = true
}

function toggleEventSelection(eventName: string, checked: boolean | 'indeterminate') {
  const active = checked === true
  if (active && !channelForm.events.includes(eventName)) {
    channelForm.events.push(eventName)
  } else if (!active) {
    channelForm.events = channelForm.events.filter(item => item !== eventName)
  }
}

function selectDefaultEvents() {
  channelForm.events = [...defaultEvents.value]
}

function selectAllEvents() {
  channelForm.events = [...availableEvents.value]
}

async function submitChannelForm() {
  formValidationError.value = ''
  const trimmedName = channelForm.name.trim()
  if (!trimmedName) {
    formValidationError.value = 'Channel name is required.'
    return
  }

  let timeoutSecs: number | null
  let cooldownSecs: number | null
  let port: number | null = null
  let agentid: number | null = null
  let duplicateCheckInterval: number | null = null
  try {
    timeoutSecs = parseOptionalInt(channelForm.timeout_secs, 'Timeout', 1)
    cooldownSecs = parseOptionalInt(channelForm.cooldown_secs, 'Cooldown', 0)
    if (channelForm.kind === 'email') {
      port = parseOptionalInt(channelForm.port, 'Port', 1, 65535)
    } else if (channelForm.kind === 'wecom_app') {
      agentid = parseOptionalInt(channelForm.agentid, 'Agent ID', 1)
      if (channelForm.enable_duplicate_check) {
        duplicateCheckInterval = parseOptionalInt(
          channelForm.duplicate_check_interval,
          'Duplicate check interval',
          1,
          14400
        )
      }
    }
  } catch (err) {
    formValidationError.value = err instanceof Error ? err.message : String(err)
    return
  }

  let payload: NotifyChannelUpsertRequest
  if (channelForm.kind === 'webhook') {
    const url = channelForm.url.trim()
    if (!isEditing.value && !url) {
      formValidationError.value = 'Webhook URL is required.'
      return
    }
    payload = {
      name: trimmedName,
      kind: 'webhook',
      enabled: channelForm.enabled,
      events: [...channelForm.events],
      timeout_secs: timeoutSecs,
      cooldown_secs: cooldownSecs,
      webhook: {
        preset: channelForm.preset,
        url: url || undefined,
        bearer_token: channelForm.bearer_token.trim() || undefined,
        clear_bearer_token: channelForm.clear_bearer_token || undefined,
        chat_id: channelForm.chat_id.trim() || undefined,
        card_url: channelForm.card_url.trim() || undefined
      }
    }
  } else if (channelForm.kind === 'wecom_app') {
    const corpid = channelForm.corpid.trim()
    const corpsecret = channelForm.corpsecret.trim()
    if (!corpid || agentid == null) {
      formValidationError.value = 'Corp ID and Agent ID are required.'
      return
    }
    if (!isEditing.value && !corpsecret) {
      formValidationError.value = 'App secret (corpsecret) is required.'
      return
    }
    payload = {
      name: trimmedName,
      kind: 'wecom_app',
      enabled: channelForm.enabled,
      events: [...channelForm.events],
      timeout_secs: timeoutSecs,
      cooldown_secs: cooldownSecs,
      wecom_app: {
        corpid,
        corpsecret: corpsecret || undefined,
        clear_corpsecret: channelForm.clear_corpsecret || undefined,
        agentid,
        msgtype: channelForm.msgtype,
        touser: channelForm.touser.trim() || undefined,
        toparty: channelForm.toparty.trim() || undefined,
        totag: channelForm.totag.trim() || undefined,
        safe: channelForm.safe,
        enable_duplicate_check: channelForm.enable_duplicate_check,
        duplicate_check_interval: duplicateCheckInterval,
        card_url: channelForm.card_url.trim() || undefined,
        api_base_url: channelForm.api_base_url.trim() || undefined
      }
    }
  } else {
    const host = channelForm.host.trim()
    const from = channelForm.from.trim()
    const recipients = channelForm.to
      .split(',')
      .map(item => item.trim())
      .filter(Boolean)
    if (!host || !from || recipients.length === 0) {
      formValidationError.value = 'SMTP host, sender (From), and at least one recipient are required.'
      return
    }
    payload = {
      name: trimmedName,
      kind: 'email',
      enabled: channelForm.enabled,
      events: [...channelForm.events],
      timeout_secs: timeoutSecs,
      cooldown_secs: cooldownSecs,
      email: {
        host,
        port,
        security: channelForm.security,
        username: channelForm.username.trim() || undefined,
        password: channelForm.password.trim() || undefined,
        clear_password: channelForm.clear_password || undefined,
        from,
        to: recipients,
        subject_prefix: channelForm.subject_prefix.trim() || undefined
      }
    }
  }

  const ok = editingChannelName.value
    ? await updateNotifyChannel(editingChannelName.value, payload)
    : await createNotifyChannel(payload)
  if (ok) {
    channelModalOpen.value = false
  }
}

function requestDeleteChannel(name: string) {
  pendingDeleteName.value = name
  deleteModalOpen.value = true
}

async function confirmDeleteChannel() {
  if (!pendingDeleteName.value) {
    return
  }
  const ok = await deleteNotifyChannel(pendingDeleteName.value)
  if (ok) {
    deleteModalOpen.value = false
    pendingDeleteName.value = null
  }
}
</script>

<template>
  <div>
    <UPageCard
      title="Notifications"
      description="Configure external alert channels, delivery defaults, and test messages."
      variant="naked"
      orientation="horizontal"
      class="mb-4"
    >
      <div class="flex flex-wrap items-center gap-2 w-fit lg:ms-auto">
        <UButton
          icon="i-lucide-refresh-cw"
          label="Refresh"
          color="neutral"
          variant="soft"
          :loading="notifyRefreshing"
          @click="refreshNotifyConfig({ manual: true })"
        />
        <UButton
          icon="i-lucide-send"
          label="Test all"
          color="neutral"
          variant="soft"
          :disabled="!canWrite || !hasEnabledChannel"
          :loading="isActionPending('notify:test-all')"
          @click="sendTestNotification()"
        />
        <UButton
          icon="i-lucide-plus"
          label="Add channel"
          :disabled="!canWrite"
          @click="openCreateModal"
        />
      </div>
    </UPageCard>

    <UAlert
      v-if="error"
      color="error"
      variant="soft"
      icon="i-lucide-circle-alert"
      :title="error"
      class="mb-4"
    />

    <UAlert
      v-if="actionResult"
      color="success"
      variant="soft"
      icon="i-lucide-circle-check"
      :title="actionResult"
      class="mb-4"
    />

    <UAlert
      v-if="notifyError"
      color="warning"
      variant="soft"
      icon="i-lucide-triangle-alert"
      :title="notifyError"
      class="mb-4"
    />

    <UPageCard
      title="Defaults"
      :description="`Shared delivery settings applied immediately to outgoing alerts and persisted to ${notifyConfigFileLabel}.`"
      variant="naked"
      orientation="horizontal"
      class="mb-4"
    >
      <UButton
        icon="i-lucide-save"
        label="Save"
        color="neutral"
        variant="soft"
        :disabled="!canWrite"
        :loading="isActionPending('notify:defaults')"
        class="w-fit lg:ms-auto"
        @click="() => void saveNotifySettings()"
      />
    </UPageCard>

    <UPageCard variant="subtle" :ui="{ container: 'divide-y divide-default' }">
      <UFormField
        name="notify.hostname"
        label="Host name"
        description="Optional host label included in alert titles and summaries. Leave blank to use the system hostname."
        class="flex max-sm:flex-col justify-between items-start gap-4"
      >
        <UInput
          v-model="notifyDefaultsDraft.hostname"
          :placeholder="notifyConfig?.effective_hostname ?? 'openapc-host'"
          class="w-56"
          :disabled="!canWrite"
        />
      </UFormField>

      <UFormField
        name="notify.timeout_secs"
        label="Delivery timeout"
        description="Maximum wait time per webhook, command hook, or SMTP send attempt."
        class="flex max-sm:flex-col justify-between items-start gap-4"
      >
        <div class="flex items-center gap-2">
          <UInput
            v-model="notifyDefaultsDraft.timeout_secs"
            type="number"
            min="1"
            class="w-36"
            :disabled="!canWrite"
          />
          <UBadge color="neutral" variant="subtle">
            s
          </UBadge>
        </div>
      </UFormField>

      <UFormField
        name="notify.cooldown_secs"
        label="Default cooldown"
        description="Suppress repeated alerts for the same channel and event within this interval. Set 0 to disable."
        class="flex max-sm:flex-col justify-between items-start gap-4"
      >
        <div class="flex items-center gap-2">
          <UInput
            v-model="notifyDefaultsDraft.cooldown_secs"
            type="number"
            min="0"
            class="w-36"
            :disabled="!canWrite"
          />
          <UBadge color="neutral" variant="subtle">
            s
          </UBadge>
        </div>
      </UFormField>

      <UFormField
        name="notify.all"
        label="Terminal broadcast"
        description="Send local wall broadcasts to logged-in users when UPS power events occur."
        class="flex max-sm:flex-col justify-between items-start gap-4"
      >
        <USwitch
          v-model="notifyDefaultsDraft.all"
          :disabled="!canWrite"
        />
      </UFormField>
    </UPageCard>

    <UPageCard
      title="Channels"
      :description="`Webhook, WeCom App, and SMTP email channels can be managed here; command hooks are read-only for safety and configured in ${notifyConfigFileLabel}.`"
      variant="naked"
      class="mb-4 mt-8"
    />

    <UPageCard variant="subtle" :ui="{ container: 'divide-y divide-default' }">
      <UFormField
        v-for="channel in notifyChannels"
        :key="channel.name"
        :name="channel.name"
        :label="channel.name"
        :description="channelDescription(channel)"
        class="flex max-sm:flex-col justify-between items-start gap-4"
      >
        <div class="flex flex-wrap items-center justify-end gap-2">
          <UBadge color="neutral" variant="subtle">
            {{ channel.kind }}
          </UBadge>
          <USwitch
            v-if="channel.editable"
            :model-value="channel.enabled"
            :disabled="!canWrite || isActionPending(`notify:toggle:${channel.name}`)"
            @update:model-value="toggleNotifyChannel(channel, $event)"
          />
          <UBadge v-else color="neutral" variant="soft">
            TOML only
          </UBadge>
          <UButton
            icon="i-lucide-send"
            color="neutral"
            variant="soft"
            :disabled="!canWrite"
            :loading="isActionPending(`notify:test:${channel.name}`)"
            @click="sendTestNotification(channel.name)"
          >
            Test
          </UButton>
          <UButton
            v-if="channel.editable"
            icon="i-lucide-pencil"
            color="neutral"
            variant="ghost"
            square
            :disabled="!canWrite"
            @click="openEditModal(channel)"
          />
          <UButton
            v-if="channel.editable"
            icon="i-lucide-trash-2"
            color="neutral"
            variant="ghost"
            square
            :disabled="!canWrite"
            @click="requestDeleteChannel(channel.name)"
          />
        </div>
      </UFormField>

      <div v-if="notifyChannels.length === 0" class="grid min-h-40 place-items-center p-8 text-center">
        <div class="space-y-2">
          <UIcon name="i-lucide-bell-off" class="mx-auto size-8 text-dimmed" />
          <div class="font-medium text-highlighted">
            No notification channels configured
          </div>
          <div class="text-sm text-muted">
            Add a webhook (Feishu, Bark, ntfy, WeCom, Discord, Slack, Telegram), WeCom App, or SMTP email channel to receive outage alerts.
          </div>
        </div>
      </div>
    </UPageCard>

    <UModal
      v-model:open="channelModalOpen"
      :title="isEditing ? `Edit channel · ${editingChannelName}` : 'Add notification channel'"
      :description="`Changes take effect immediately and are persisted atomically to ${notifyConfigFileLabel}.`"
    >
      <template #body>
        <div class="space-y-4">
          <UAlert
            v-if="formValidationError"
            color="error"
            variant="soft"
            icon="i-lucide-circle-alert"
            :title="formValidationError"
          />

          <div class="grid gap-4 sm:grid-cols-2">
            <UFormField label="Name" required>
              <UInput
                v-model="channelForm.name"
                placeholder="feishu"
                class="w-full"
                :disabled="isEditing"
              />
            </UFormField>

            <UFormField label="Type" required>
              <USelect
                v-model="channelForm.kind"
                :items="channelKindItems"
                value-key="value"
                label-key="label"
                class="w-full"
                :disabled="isEditing"
              />
            </UFormField>
          </div>

          <UFormField label="Enabled" class="flex items-center justify-between gap-4">
            <USwitch v-model="channelForm.enabled" />
          </UFormField>

          <template v-if="channelForm.kind === 'webhook'">
            <UFormField
              label="Preset"
              :description="isWeComPreset ? 'WeCom (Text) and News Card display in both WeCom and WeChat plugin; Markdown and Template Card require the WeCom app.' : undefined"
            >
              <USelect
                v-model="channelForm.preset"
                :items="presetItems"
                value-key="value"
                label-key="label"
                class="w-full"
              />
            </UFormField>

            <UAlert
              v-if="isEditing && (channelForm.url_source === 'file' || channelForm.bearer_token_file)"
              color="neutral"
              variant="soft"
              icon="i-lucide-info"
              :title="`Local secret file configured in ${notifyConfigFileLabel}`"
              :description="[
                channelForm.url_file ? `URL file: ${channelForm.url_file}` : null,
                channelForm.bearer_token_file ? `Bearer token file: ${channelForm.bearer_token_file}` : null,
                'Leave the fields below blank to keep the existing server file secret, or enter a new inline value to replace it. File paths can only be edited in TOML on the host.'
              ].filter(Boolean).join(' · ')"
            />

            <UFormField
              label="Webhook URL"
              :required="!isEditing"
              :description="isEditing && channelForm.url_configured ? 'Leave blank to keep the existing saved URL.' : undefined"
            >
              <UInput
                v-model="channelForm.url"
                type="password"
                :placeholder="isEditing && channelForm.url_configured ? 'Configured (leave blank to keep)' : 'https://open.feishu.cn/open-apis/bot/v2/hook/...'"
                class="w-full"
              />
            </UFormField>

            <UFormField
              v-if="channelForm.preset === 'telegram'"
              label="Telegram chat ID"
              required
            >
              <UInput
                v-model="channelForm.chat_id"
                placeholder="123456789"
                class="w-full"
              />
            </UFormField>

            <UFormField
              v-if="showWebhookCardUrl"
              label="Card link URL (optional)"
              description="Target URL opened when tapping the News or Template Card. Defaults to the OpenAPC repository URL if blank."
            >
              <UInput
                v-model="channelForm.card_url"
                placeholder="https://ups.example.com"
                class="w-full"
              />
            </UFormField>

            <UFormField
              label="Bearer token (optional)"
              :description="isEditing && channelForm.bearer_token_configured ? 'Leave blank to keep the existing bearer token.' : undefined"
            >
              <UInput
                v-model="channelForm.bearer_token"
                type="password"
                :placeholder="isEditing && channelForm.bearer_token_configured ? 'Configured (leave blank to keep)' : 'Optional'"
                class="w-full"
                :disabled="channelForm.clear_bearer_token"
              />
            </UFormField>

            <UCheckbox
              v-if="isEditing && channelForm.bearer_token_configured"
              v-model="channelForm.clear_bearer_token"
              label="Remove saved bearer token"
            />
          </template>

          <template v-else-if="channelForm.kind === 'wecom_app'">
            <UAlert
              v-if="isEditing && channelForm.corpsecret_source === 'file' && channelForm.corpsecret_file"
              color="neutral"
              variant="soft"
              icon="i-lucide-info"
              :title="`Local secret file configured in ${notifyConfigFileLabel}`"
              :description="`Secret file: ${channelForm.corpsecret_file} · Leave App secret blank to keep it, or enter an inline secret to replace it.`"
            />

            <div class="grid gap-4 sm:grid-cols-2">
              <UFormField label="Corp ID (corpid)" required>
                <UInput
                  v-model="channelForm.corpid"
                  placeholder="ww1234567890abcdef"
                  class="w-full"
                />
              </UFormField>

              <UFormField label="Agent ID (agentid)" required>
                <UInput
                  v-model="channelForm.agentid"
                  type="number"
                  min="1"
                  placeholder="1000002"
                  class="w-full"
                />
              </UFormField>
            </div>

            <UFormField
              label="App secret (corpsecret)"
              :required="!isEditing"
              :description="isEditing && channelForm.corpsecret_configured ? 'Leave blank to keep the existing saved secret.' : undefined"
            >
              <UInput
                v-model="channelForm.corpsecret"
                type="password"
                :placeholder="isEditing && channelForm.corpsecret_configured ? 'Configured (leave blank to keep)' : 'App secret'"
                class="w-full"
                :disabled="channelForm.clear_corpsecret"
              />
            </UFormField>

            <UFormField label="Message format (msgtype)">
              <USelect
                v-model="channelForm.msgtype"
                :items="wecomAppMsgTypeItems"
                value-key="value"
                label-key="label"
                class="w-full"
              />
            </UFormField>

            <div class="grid gap-4 sm:grid-cols-3">
              <UFormField
                label="touser"
                description="Defaults to @all if touser, toparty, and totag are all blank."
              >
                <UInput
                  v-model="channelForm.touser"
                  placeholder="@all or user1|user2"
                  class="w-full"
                />
              </UFormField>

              <UFormField label="toparty (optional)">
                <UInput
                  v-model="channelForm.toparty"
                  placeholder="1|2"
                  class="w-full"
                />
              </UFormField>

              <UFormField label="totag (optional)">
                <UInput
                  v-model="channelForm.totag"
                  placeholder="10|11"
                  class="w-full"
                />
              </UFormField>
            </div>

            <UFormField
              v-if="showWeComAppCardUrl"
              label="Card link URL (optional)"
              description="Required by WeCom for textcard/news/template_card; defaults to the OpenAPC repository URL if blank."
            >
              <UInput
                v-model="channelForm.card_url"
                placeholder="https://ups.example.com"
                class="w-full"
              />
            </UFormField>

            <UFormField
              label="API base URL (optional)"
              description="Leave blank for https://qyapi.weixin.qq.com, or specify a reverse proxy URL for WeCom trusted IP allowlisting."
            >
              <UInput
                v-model="channelForm.api_base_url"
                placeholder="https://qyapi.weixin.qq.com"
                class="w-full"
              />
            </UFormField>

            <UFormField
              v-if="channelForm.msgtype === 'text'"
              label="Confidential message (safe)"
              description="Restrict forwarding and copying for text messages."
              class="flex items-center justify-between gap-4"
            >
              <USwitch v-model="channelForm.safe" />
            </UFormField>

            <UFormField
              label="WeCom duplicate check"
              description="Enable server-side duplicate check within the configured interval."
              class="flex items-center justify-between gap-4"
            >
              <USwitch v-model="channelForm.enable_duplicate_check" />
            </UFormField>

            <UFormField
              v-if="channelForm.enable_duplicate_check"
              label="Duplicate check interval (s)"
              description="1 to 14400 seconds (WeCom defaults to 1800s if left blank)."
            >
              <UInput
                v-model="channelForm.duplicate_check_interval"
                type="number"
                min="1"
                max="14400"
                placeholder="1800"
                class="w-full"
              />
            </UFormField>
          </template>

          <template v-else>
            <div class="grid gap-4 sm:grid-cols-3">
              <UFormField label="SMTP host" required class="sm:col-span-2">
                <UInput
                  v-model="channelForm.host"
                  placeholder="smtp.example.com"
                  class="w-full"
                />
              </UFormField>

              <UFormField label="Port">
                <UInput
                  v-model="channelForm.port"
                  type="number"
                  min="1"
                  max="65535"
                  placeholder="Default"
                  class="w-full"
                />
              </UFormField>
            </div>

            <div class="grid gap-4 sm:grid-cols-2">
              <UFormField label="Security">
                <USelect
                  v-model="channelForm.security"
                  :items="securityItems"
                  value-key="value"
                  label-key="label"
                  class="w-full"
                />
              </UFormField>

              <UFormField label="Subject prefix">
                <UInput
                  v-model="channelForm.subject_prefix"
                  placeholder="[OpenAPC]"
                  class="w-full"
                />
              </UFormField>
            </div>

            <UFormField label="From" required>
              <UInput
                v-model="channelForm.from"
                placeholder="OpenAPC <alerts@example.com>"
                class="w-full"
              />
            </UFormField>

            <UFormField label="Recipients" required description="Separate multiple email addresses with commas.">
              <UInput
                v-model="channelForm.to"
                placeholder="admin@example.com, ops@example.com"
                class="w-full"
              />
            </UFormField>

            <div class="grid gap-4 sm:grid-cols-2">
              <UFormField label="Username">
                <UInput
                  v-model="channelForm.username"
                  placeholder="Optional"
                  class="w-full"
                />
              </UFormField>

              <UFormField
                label="Password"
                :description="isEditing && channelForm.password_file ? `Loaded from host file ${channelForm.password_file} (leave blank to keep, or enter an inline password to replace).` : undefined"
              >
                <UInput
                  v-model="channelForm.password"
                  type="password"
                  :placeholder="isEditing && channelForm.password_configured ? 'Configured (leave blank to keep)' : 'Optional'"
                  class="w-full"
                  :disabled="channelForm.clear_password"
                />
              </UFormField>
            </div>

            <UCheckbox
              v-if="isEditing && channelForm.password_configured"
              v-model="channelForm.clear_password"
              label="Remove saved password"
            />
          </template>

          <div class="grid gap-4 sm:grid-cols-2">
            <UFormField label="Cooldown override (s)">
              <UInput
                v-model="channelForm.cooldown_secs"
                type="number"
                min="0"
                :placeholder="`${notifyConfig?.cooldown_secs ?? 60} (default)`"
                class="w-full"
              />
            </UFormField>

            <UFormField label="Timeout override (s)">
              <UInput
                v-model="channelForm.timeout_secs"
                type="number"
                min="1"
                :placeholder="`${notifyConfig?.timeout_secs ?? 8} (default)`"
                class="w-full"
              />
            </UFormField>
          </div>

          <UFormField label="Subscribed events">
            <div class="mb-2 flex items-center gap-2">
              <UButton
                label="Defaults"
                color="neutral"
                variant="ghost"
                size="xs"
                @click="selectDefaultEvents"
              />
              <UButton
                label="All"
                color="neutral"
                variant="ghost"
                size="xs"
                @click="selectAllEvents"
              />
            </div>
            <div class="grid grid-cols-2 gap-2">
              <UCheckbox
                v-for="eventName in availableEvents"
                :key="eventName"
                :model-value="channelForm.events.includes(eventName)"
                :label="eventKindLabel(eventName)"
                @update:model-value="toggleEventSelection(eventName, $event)"
              />
            </div>
          </UFormField>
        </div>
      </template>

      <template #footer>
        <div class="flex w-full justify-end gap-2">
          <UButton
            label="Cancel"
            color="neutral"
            variant="soft"
            @click="channelModalOpen = false"
          />
          <UButton
            icon="i-lucide-save"
            :label="isEditing ? 'Save changes' : 'Add channel'"
            :loading="isActionPending('notify:save')"
            @click="submitChannelForm"
          />
        </div>
      </template>
    </UModal>

    <UModal
      v-model:open="deleteModalOpen"
      title="Delete notification channel"
      :description="`Remove channel ${pendingDeleteName ?? ''} from ${notifyConfigFileLabel} and stop sending alerts to it?`"
    >
      <template #footer>
        <div class="flex w-full justify-end gap-2">
          <UButton
            label="Cancel"
            color="neutral"
            variant="soft"
            @click="deleteModalOpen = false"
          />
          <UButton
            icon="i-lucide-trash-2"
            label="Delete"
            color="error"
            :loading="pendingDeleteName ? isActionPending(`notify:delete:${pendingDeleteName}`) : false"
            @click="confirmDeleteChannel"
          />
        </div>
      </template>
    </UModal>
  </div>
</template>
