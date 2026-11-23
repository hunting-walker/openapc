<script setup lang="ts">
import { onMounted } from 'vue'
import { useRouter } from 'vue-router'
import { useOpenApc } from '../../composables/useOpenApc'

const router = useRouter()
const {
  isActionPending,
  error,
  actionResult,
  targetError,
  highlightedSettings,
  settingDrafts,
  canWrite,
  canPowerOff,
  shutdownTarget,
  shutdownSeconds,
  confirmPowerOff,
  ensureShutdownTarget,
  canWriteSetting,
  settingOptions,
  settingInputAttrs,
  settingRangeLabel,
  runTestCommand,
  scheduleOutputShutdown,
  writeSetting,
  settingLabel,
  settingDescription,
  settingValue,
  settingRiskLabel,
  settingRiskColor,
  settingAvailabilityColor
} = useOpenApc()

onMounted(() => {
  ensureShutdownTarget()
})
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

    <UPageGrid class="mb-8 lg:grid-cols-3 gap-4 sm:gap-6 lg:gap-px">
      <UPageCard
        icon="i-lucide-stethoscope"
        title="Self-test"
        description="Start a PowerChute-compatible battery self-test."
        variant="subtle"
        :ui="{
          wrapper: 'items-start',
          leading: 'p-2.5 rounded-full bg-primary/10 ring ring-inset ring-primary/25'
        }"
        class="lg:rounded-none first:rounded-l-lg"
      >
        <UButton
          icon="i-lucide-play"
          :disabled="!canWrite"
          :loading="isActionPending('control:self-test')"
          @click="runTestCommand('self-test')"
        >
          Start
        </UButton>
      </UPageCard>

      <UPageCard
        icon="i-lucide-gauge"
        title="Runtime calibration"
        description="Start or abort the UPS runtime calibration command."
        variant="subtle"
        :ui="{
          wrapper: 'items-start',
          leading: 'p-2.5 rounded-full bg-primary/10 ring ring-inset ring-primary/25'
        }"
        class="lg:rounded-none"
      >
        <div class="flex flex-wrap gap-2">
          <UButton
            icon="i-lucide-play"
            :disabled="!canWrite"
            :loading="isActionPending('control:runtime-calibration')"
            @click="runTestCommand('runtime-calibration')"
          >
            Start
          </UButton>
          <UButton
            icon="i-lucide-square"
            color="neutral"
            variant="soft"
            :disabled="!canWrite"
            :loading="isActionPending('control:abort-runtime-calibration')"
            @click="runTestCommand('abort-runtime-calibration')"
          >
            Abort
          </UButton>
        </div>
      </UPageCard>

      <UPageCard
        icon="i-lucide-power"
        title="Output shutdown"
        description="Schedule delayed UPS output shutdown through the protected API endpoint."
        variant="subtle"
        :ui="{
          wrapper: 'items-start',
          leading: 'p-2.5 rounded-full bg-warning/10 ring ring-inset ring-warning/25'
        }"
        class="lg:rounded-none last:rounded-r-lg"
      >
        <div class="space-y-3">
          <UFormField label="Delay seconds">
            <UInput
              v-model="shutdownSeconds"
              type="number"
              min="0"
              class="w-full"
              :disabled="!canPowerOff"
            />
          </UFormField>
          <UCheckbox
            v-model="confirmPowerOff"
            label="Confirm output shutdown"
            :disabled="!canPowerOff"
          />
          <UButton
            icon="i-lucide-power-off"
            color="warning"
            :disabled="!canPowerOff || !confirmPowerOff"
            :loading="isActionPending('control:output-shutdown')"
            @click="scheduleOutputShutdown"
          >
            Schedule
          </UButton>
        </div>
      </UPageCard>
    </UPageGrid>

    <UPageCard variant="subtle" :ui="{ container: 'divide-y divide-default' }" class="mb-8">
      <UFormField
        label="API policy"
        description="Current TOML gates for browser-triggered UPS operations."
        class="flex max-sm:flex-col justify-between items-start gap-4"
      >
        <div class="flex flex-wrap items-center justify-end gap-2">
          <UBadge :color="canWrite ? 'success' : 'neutral'" variant="soft">
            writes {{ canWrite ? 'enabled' : 'disabled' }}
          </UBadge>
          <UBadge :color="canPowerOff ? 'warning' : 'neutral'" variant="soft">
            output shutdown {{ canPowerOff ? 'enabled' : 'disabled' }}
          </UBadge>
        </div>
      </UFormField>

      <UFormField
        label="Shutdown target"
        :description="targetError || 'PowerChute-compatible HID path selected for delayed output shutdown.'"
        class="flex max-sm:flex-col justify-between items-start gap-4"
      >
        <div class="flex flex-wrap items-center justify-end gap-2">
          <UBadge color="neutral" variant="subtle">
            {{ shutdownTarget?.target ?? '-' }}
          </UBadge>
          <UBadge :color="targetError ? 'warning' : 'neutral'" variant="soft">
            {{ shutdownTarget?.current ?? '-' }}
          </UBadge>
        </div>
      </UFormField>
    </UPageCard>

    <UPageCard
      title="UPS tuning"
      description="General PowerChute settings that can be changed through the settings API."
      variant="naked"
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
