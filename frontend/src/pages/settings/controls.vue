<script setup lang="ts">
import { useRouter } from 'vue-router'
import { useOpenApc } from '../../composables/useOpenApc'

const router = useRouter()
const {
  loading,
  highlightedSettings,
  settingDrafts,
  canWriteSetting,
  settingOptions,
  writeSetting,
  settingLabel,
  settingDescription,
  settingValue,
  settingRiskLabel,
  settingRiskColor,
  settingAvailabilityColor
} = useOpenApc()
</script>

<template>
  <div>
    <UPageCard
      title="Operational controls"
      description="Settings operators usually check or change while tuning UPS behavior."
      variant="naked"
      orientation="horizontal"
      class="mb-4"
    >
      <UButton
        icon="i-lucide-list-filter"
        label="Browse all"
        color="neutral"
        variant="soft"
        class="w-fit lg:ms-auto"
        @click="router.push('/settings/browser')"
      />
    </UPageCard>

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
              class="w-56"
              :disabled="!canWriteSetting(setting)"
            />
            <UButton
              icon="i-lucide-save"
              color="neutral"
              variant="soft"
              :disabled="!canWriteSetting(setting)"
              :loading="loading"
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
          <div class="font-medium text-highlighted">No PowerChute controls loaded</div>
          <div class="text-sm text-muted">Connect to the agent and refresh settings.</div>
        </div>
      </div>
    </UPageCard>
  </div>
</template>
