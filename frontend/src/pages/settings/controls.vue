<script setup lang="ts">
import { onMounted, watch } from 'vue'
import { useRouter } from 'vue-router'
import { useOpenApc } from '../../composables/useOpenApc'

const router = useRouter()
const {
  connected,
  settingsRefreshing,
  isActionPending,
  error,
  actionResult,
  settingsError,
  powerChuteUnavailableReason,
  highlightedSettings,
  settingDrafts,
  canWriteSetting,
  settingOptions,
  settingInputAttrs,
  settingRangeLabel,
  ensureSettings,
  refreshAllSettings,
  writeSetting,
  settingLabel,
  settingDescription,
  settingValue,
  settingRiskLabel,
  settingRiskColor,
  settingAvailabilityColor
} = useOpenApc()

onMounted(() => {
  if (connected.value) {
    void ensureSettings()
  }
})

watch(connected, (isConnected) => {
  if (isConnected) {
    void ensureSettings()
  }
})
</script>

<template>
  <div>
    <UPageCard
      title="UPS tuning"
      description="PowerChute settings operators usually check or adjust while tuning UPS behavior."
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
          :loading="settingsRefreshing"
          @click="refreshAllSettings({ manual: true, force: true })"
        />
        <UButton
          icon="i-lucide-power"
          label="UPS actions"
          color="neutral"
          variant="soft"
          @click="router.push('/controls')"
        />
        <UButton
          icon="i-lucide-list-filter"
          label="Browse all"
          color="neutral"
          variant="soft"
          @click="router.push('/settings/browser')"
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
      v-if="settingsError"
      color="warning"
      variant="soft"
      icon="i-lucide-triangle-alert"
      :title="settingsError"
      class="mb-4"
    />

    <UAlert
      v-if="powerChuteUnavailableReason"
      color="neutral"
      variant="soft"
      icon="i-lucide-info"
      :title="powerChuteUnavailableReason"
      description="Live UPS actions remain available under Controls."
      class="mb-4"
    />

    <UPageCard variant="subtle" :ui="{ container: 'divide-y divide-default' }">
      <UFormField
        v-for="setting in highlightedSettings"
        :key="setting.name"
        :name="setting.name"
        :label="settingLabel(setting)"
        :description="settingDescription(setting)"
        class="flex max-sm:flex-col justify-between items-start gap-4"
      >
        <div class="flex min-w-0 flex-wrap items-center justify-end gap-2">
          <template v-if="setting.access !== 'read'">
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
              class="w-56"
              :disabled="!canWriteSetting(setting)"
            />
            <UBadge v-if="settingRangeLabel(setting)" color="neutral" variant="subtle">
              {{ settingRangeLabel(setting) }}
            </UBadge>
            <UButton
              icon="i-lucide-save"
              color="neutral"
              variant="soft"
              :disabled="!canWriteSetting(setting)"
              :loading="isActionPending(`setting:${setting.name}`)"
              @click="writeSetting(setting)"
            >
              Write
            </UButton>
          </template>
          <UBadge v-else :color="settingAvailabilityColor(setting)" variant="soft">
            {{ settingValue(setting) }}
          </UBadge>
          <UBadge :color="settingRiskColor(setting)" variant="subtle">
            {{ settingRiskLabel(setting) }}
          </UBadge>
        </div>
      </UFormField>

      <div v-if="highlightedSettings.length === 0" class="grid min-h-40 place-items-center p-8 text-center">
        <div class="space-y-2">
          <UIcon name="i-lucide-sliders-horizontal" class="mx-auto size-8 text-dimmed" />
          <div class="font-medium text-highlighted">
            No PowerChute controls loaded
          </div>
          <div class="text-sm text-muted">
            Connect to the agent and refresh settings.
          </div>
        </div>
      </div>
    </UPageCard>
  </div>
</template>
