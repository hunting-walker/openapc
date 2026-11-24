<script setup lang="ts">
import { onMounted } from 'vue'
import { useOpenApc } from '../composables/useOpenApc'

const {
  isActionPending,
  error,
  actionResult,
  targetError,
  canWrite,
  canPowerOff,
  shutdownTarget,
  shutdownSeconds,
  confirmPowerOff,
  ensureShutdownTarget,
  runTestCommand,
  scheduleOutputShutdown
} = useOpenApc()

onMounted(() => {
  ensureShutdownTarget()
})
</script>

<template>
  <UDashboardPanel id="controls">
    <template #header>
      <UDashboardNavbar title="Controls">
        <template #leading>
          <UDashboardSidebarCollapse />
        </template>
      </UDashboardNavbar>
    </template>

    <template #body>
      <div class="space-y-6">
        <UAlert
          v-if="error"
          color="error"
          variant="soft"
          icon="i-lucide-circle-alert"
          :title="error"
        />
        <UAlert
          v-if="actionResult"
          color="success"
          variant="soft"
          icon="i-lucide-circle-check"
          :title="actionResult"
        />

        <UPageGrid class="lg:grid-cols-3 gap-4 sm:gap-6 lg:gap-px">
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
            description="Schedule UPS output power-off through the guarded API endpoint."
            variant="subtle"
            :ui="{
              wrapper: 'items-start',
              leading: 'p-2.5 rounded-full bg-primary/10 ring ring-inset ring-primary/25'
            }"
            class="lg:rounded-none last:rounded-r-lg"
          >
            <div class="space-y-3">
              <UFormField label="Delay seconds">
                <UInput
                  v-model="shutdownSeconds"
                  type="number"
                  min="0"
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

        <div class="grid gap-6 lg:grid-cols-2">
          <UCard>
            <template #header>
              <p class="font-semibold text-highlighted">
                API policy
              </p>
            </template>

            <dl class="space-y-3 text-sm">
              <div class="flex justify-between gap-4">
                <dt class="text-muted">
                  Writes
                </dt>
                <dd>
                  <UBadge :color="canWrite ? 'success' : 'neutral'" variant="soft">
                    {{ canWrite ? 'enabled' : 'disabled' }}
                  </UBadge>
                </dd>
              </div>
              <div class="flex justify-between gap-4">
                <dt class="text-muted">
                  Output shutdown
                </dt>
                <dd>
                  <UBadge :color="canPowerOff ? 'warning' : 'neutral'" variant="soft">
                    {{ canPowerOff ? 'enabled' : 'disabled' }}
                  </UBadge>
                </dd>
              </div>
              <div class="flex justify-between gap-4">
                <dt class="text-muted">
                  Shutdown target
                </dt>
                <dd class="truncate text-highlighted">
                  {{ shutdownTarget?.target ?? '-' }}
                </dd>
              </div>
              <div class="flex justify-between gap-4">
                <dt class="text-muted">
                  Target value
                </dt>
                <dd class="text-highlighted">
                  {{ shutdownTarget?.current ?? '-' }}
                </dd>
              </div>
            </dl>
          </UCard>

          <UAlert
            v-if="targetError"
            color="warning"
            variant="soft"
            icon="i-lucide-triangle-alert"
            :title="targetError"
          />
        </div>
      </div>
    </template>
  </UDashboardPanel>
</template>
