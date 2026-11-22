<script setup lang="ts">
import { useRouter } from 'vue-router'
import { useOpenApc } from '../../composables/useOpenApc'

const router = useRouter()
const {
  loading,
  error,
  actionResult,
  settingsError,
  canWrite,
  notifyChannels,
  generalConfigSettings,
  generalConfigDrafts,
  generalSettings,
  settingDrafts,
  visibleSettingDomainCards,
  canWriteGeneralConfig,
  canWriteSetting,
  settingOptions,
  settingInputAttrs,
  generalConfigInputAttrs,
  settingRangeLabel,
  settingLabel,
  settingDescription,
  settingValue,
  settingAvailabilityColor,
  writeGeneralConfigSetting,
  writeSetting,
  sendTestNotification,
  refreshGeneralConfigSettings,
  refreshSettings,
  openSettingsDomain
} = useOpenApc()

function refreshGeneralSettings() {
  void Promise.all([refreshGeneralConfigSettings(), refreshSettings()])
}

function browseDomain(domain: string) {
  openSettingsDomain(domain)
  void router.push('/settings/browser')
}
</script>

<template>
  <div>
    <UPageCard
      title="General settings"
      description="Runtime OpenAPC settings and general PowerChute configuration exposed through the API."
      variant="naked"
      orientation="horizontal"
      class="mb-4"
    >
      <UButton
        icon="i-lucide-refresh-cw"
        label="Refresh"
        color="neutral"
        variant="soft"
        :loading="loading"
        class="w-fit lg:ms-auto"
        @click="refreshGeneralSettings"
      />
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
      v-if="settingsError"
      color="warning"
      variant="soft"
      icon="i-lucide-triangle-alert"
      :title="settingsError"
      class="mb-4"
    />

    <UPageCard
      title="OpenAPC"
      description="Agent event thresholds and timing that are applied by the running service."
      variant="naked"
      class="mb-4"
    />

    <UPageCard variant="subtle" :ui="{ container: 'divide-y divide-default' }">
      <UFormField
        v-for="setting in generalConfigSettings"
        :key="setting.name"
        :name="setting.name"
        :label="setting.label"
        :description="setting.description"
        class="flex max-sm:flex-col justify-between items-start gap-4"
      >
        <div class="flex min-w-0 flex-wrap items-center justify-end gap-2">
          <UBadge color="neutral" variant="subtle">
            {{ setting.name }}
          </UBadge>
          <USwitch
            v-if="setting.value_kind === 'boolean'"
            :model-value="generalConfigDrafts[setting.name] === 'true'"
            :disabled="!canWriteGeneralConfig(setting)"
            @update:model-value="generalConfigDrafts[setting.name] = $event ? 'true' : 'false'"
          />
          <UInput
            v-else
            v-model="generalConfigDrafts[setting.name]"
            v-bind="generalConfigInputAttrs(setting)"
            class="w-36"
            :disabled="!canWriteGeneralConfig(setting)"
          />
          <UBadge v-if="setting.unit" color="neutral" variant="subtle">
            {{ setting.unit }}
          </UBadge>
          <UButton
            icon="i-lucide-save"
            color="neutral"
            variant="soft"
            :disabled="!canWriteGeneralConfig(setting)"
            :loading="loading"
            @click="writeGeneralConfigSetting(setting)"
          >
            Save
          </UButton>
        </div>
      </UFormField>

      <div v-if="generalConfigSettings.length === 0" class="grid min-h-40 place-items-center p-8 text-center">
        <div class="space-y-2">
          <UIcon name="i-lucide-sliders-horizontal" class="mx-auto size-8 text-dimmed" />
          <div class="font-medium text-highlighted">
            No OpenAPC general settings loaded
          </div>
        </div>
      </div>
    </UPageCard>

    <UPageCard
      title="External notifications"
      description="Webhook, command hook, and SMTP email channels configured in openapc.toml."
      variant="naked"
      orientation="horizontal"
      class="mb-4 mt-8"
    >
      <UButton
        v-if="notifyChannels.some(channel => channel.enabled)"
        icon="i-lucide-send"
        label="Test all enabled"
        color="neutral"
        variant="soft"
        :disabled="!canWrite"
        :loading="loading"
        class="w-fit lg:ms-auto"
        @click="sendTestNotification()"
      />
    </UPageCard>

    <UPageCard variant="subtle" :ui="{ container: 'divide-y divide-default' }">
      <UFormField
        v-for="channel in notifyChannels"
        :key="channel.name"
        :name="channel.name"
        :label="channel.name"
        :description="`${channel.detail} · ${channel.events.length} events · ${channel.cooldown_secs}s cooldown`"
        class="flex max-sm:flex-col justify-between items-start gap-4"
      >
        <div class="flex flex-wrap items-center justify-end gap-2">
          <UBadge color="neutral" variant="subtle">
            {{ channel.kind }}
          </UBadge>
          <UBadge :color="channel.enabled ? 'success' : 'neutral'" variant="soft">
            {{ channel.enabled ? 'enabled' : 'disabled' }}
          </UBadge>
          <UButton
            icon="i-lucide-send"
            color="neutral"
            variant="soft"
            :disabled="!canWrite"
            :loading="loading"
            @click="sendTestNotification(channel.name)"
          >
            Send test
          </UButton>
        </div>
      </UFormField>

      <div v-if="notifyChannels.length === 0" class="grid min-h-32 place-items-center p-8 text-center">
        <div class="space-y-2">
          <UIcon name="i-lucide-bell-off" class="mx-auto size-8 text-dimmed" />
          <div class="font-medium text-highlighted">
            No external notification channels configured
          </div>
          <p class="text-sm text-muted">
            Configure [[notify.webhooks]], [[notify.commands]], or [[notify.emails]] in openapc.toml and restart openapc-agent.
          </p>
        </div>
      </div>
    </UPageCard>

    <UPageCard
      title="PowerChute"
      description="General UPS configuration values allowed through the generic PowerChute write API."
      variant="naked"
      class="mb-4 mt-8"
    />

    <UPageCard variant="subtle" :ui="{ container: 'divide-y divide-default' }">
      <UFormField
        v-for="setting in generalSettings"
        :key="setting.name"
        :name="setting.name"
        :label="settingLabel(setting)"
        :description="settingDescription(setting)"
        class="flex max-sm:flex-col justify-between items-start gap-4"
      >
        <div class="flex min-w-0 flex-wrap items-center justify-end gap-2">
          <UBadge color="neutral" variant="subtle">
            {{ setting.domain }}
          </UBadge>
          <USelect
            v-if="settingOptions(setting).length"
            v-model="settingDrafts[setting.name]"
            :items="settingOptions(setting)"
            value-key="value"
            label-key="label"
            class="w-56"
            :disabled="!canWriteSetting(setting)"
          />
          <UInput
            v-else
            v-model="settingDrafts[setting.name]"
            v-bind="settingInputAttrs(setting)"
            class="w-40"
            :disabled="!canWriteSetting(setting)"
          />
          <UBadge v-if="settingRangeLabel(setting)" color="neutral" variant="subtle">
            {{ settingRangeLabel(setting) }}
          </UBadge>
          <UBadge :color="settingAvailabilityColor(setting)" variant="soft">
            {{ settingValue(setting) }}
          </UBadge>
          <UButton
            icon="i-lucide-save"
            color="neutral"
            variant="soft"
            :disabled="!canWriteSetting(setting)"
            :loading="loading"
            @click="writeSetting(setting)"
          >
            Save
          </UButton>
          <UButton
            icon="i-lucide-arrow-right"
            color="neutral"
            variant="ghost"
            square
            @click="browseDomain(setting.domain)"
          />
        </div>
      </UFormField>

      <div v-if="generalSettings.length === 0" class="grid min-h-40 place-items-center p-8 text-center">
        <div class="space-y-2">
          <UIcon name="i-lucide-sliders-horizontal" class="mx-auto size-8 text-dimmed" />
          <div class="font-medium text-highlighted">
            No PowerChute general settings loaded
          </div>
        </div>
      </div>
    </UPageCard>

    <UPageCard
      title="Domains"
      description="PowerChute points grouped by the UPS capability they affect."
      variant="naked"
      class="mb-4 mt-8"
    />

    <UPageCard variant="subtle" :ui="{ container: 'divide-y divide-default' }">
      <UFormField
        v-for="domain in visibleSettingDomainCards"
        :key="domain.id"
        :name="domain.id"
        :label="domain.label"
        :description="domain.description"
        class="flex max-sm:flex-col justify-between items-start gap-4"
      >
        <div class="flex flex-wrap items-center justify-end gap-2">
          <UBadge color="neutral" variant="subtle">
            {{ domain.total }}
          </UBadge>
          <UBadge v-if="domain.writable" color="primary" variant="soft">
            {{ domain.writable }} writable
          </UBadge>
          <UBadge v-if="domain.unavailable" color="warning" variant="soft">
            {{ domain.unavailable }} missing
          </UBadge>
          <UButton
            icon="i-lucide-arrow-right"
            color="neutral"
            variant="ghost"
            square
            @click="browseDomain(domain.id)"
          />
        </div>
      </UFormField>
    </UPageCard>
  </div>
</template>
