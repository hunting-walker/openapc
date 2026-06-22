<script setup lang="ts">
import { useDashboard } from '../composables/useDashboard'
import { useOpenApc } from '../composables/useOpenApc'

const { isNotificationsSlideoverOpen } = useDashboard()
const {
  loading,
  error,
  actionResult,
  autoRefresh,
  health,
  snapshotResponse,
  snapshot,
  config,
  history,
  metricCards,
  dashboardStatus,
  healthTone,
  settingsStats,
  powerSettings,
  protectionCards,
  lastRefreshLabel,
  apiBaseLabel,
  refreshAll,
  selectSetting,
  settingValue,
  formatTime
} = useOpenApc()
</script>

<template>
  <UDashboardPanel id="dashboard">
    <template #header>
      <UDashboardNavbar title="Dashboard" :ui="{ right: 'gap-3' }">
        <template #leading>
          <UDashboardSidebarCollapse />
        </template>

        <template #right>
          <UTooltip text="Notifications" :shortcuts="['N']">
            <UButton
              color="neutral"
              variant="ghost"
              square
              @click="isNotificationsSlideoverOpen = true"
            >
              <UChip color="error" inset :show="false">
                <UIcon name="i-lucide-bell" class="size-5 shrink-0" />
              </UChip>
            </UButton>
          </UTooltip>

          <UTooltip text="Refresh">
            <UButton
              icon="i-lucide-refresh-cw"
              color="neutral"
              variant="ghost"
              square
              :loading="loading"
              @click="refreshAll"
            />
          </UTooltip>
        </template>
      </UDashboardNavbar>

      <UDashboardToolbar>
        <template #left>
          <div class="flex flex-wrap items-center gap-x-4 gap-y-2 text-sm text-muted">
            <div class="flex items-center gap-2">
              <UIcon name="i-lucide-clock" class="size-4" />
              <span>{{ formatTime(snapshotResponse?.timestamp_secs) }}</span>
            </div>
            <div class="flex items-center gap-2">
              <UIcon name="i-lucide-refresh-cw" class="size-4" />
              <span>{{ lastRefreshLabel }}</span>
            </div>
            <div class="hidden items-center gap-2 lg:flex">
              <UIcon name="i-lucide-server" class="size-4" />
              <span>{{ apiBaseLabel }}</span>
            </div>
          </div>
        </template>

        <template #right>
          <UCheckbox v-model="autoRefresh" label="Live refresh" />
        </template>
      </UDashboardToolbar>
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

        <UCard>
          <div class="flex flex-col gap-6 lg:flex-row lg:items-start lg:justify-between">
            <div class="min-w-0">
              <div class="flex items-center gap-3">
                <UBadge :color="dashboardStatus.tone" variant="soft" size="lg" square>
                  <UIcon :name="dashboardStatus.icon" class="size-5" />
                </UBadge>
                <UBadge :color="healthTone" variant="subtle">
                  {{ health?.status ?? 'unknown' }}
                </UBadge>
              </div>

              <p class="mt-6 text-sm font-medium text-muted">Current state</p>
              <h1 class="mt-2 text-3xl font-semibold text-highlighted">
                {{ dashboardStatus.label }}
              </h1>
              <p class="mt-2 text-sm leading-6 text-muted">
                {{ dashboardStatus.detail }}
              </p>
            </div>

            <dl class="grid min-w-0 gap-4 sm:grid-cols-3 lg:w-xl">
              <div>
                <dt class="text-sm text-muted">Model</dt>
                <dd class="mt-1 truncate font-medium text-highlighted">
                  {{ snapshot?.model ?? '-' }}
                </dd>
              </div>
              <div>
                <dt class="text-sm text-muted">Driver</dt>
                <dd class="mt-1 truncate font-medium text-highlighted">
                  {{ snapshotResponse?.driver ?? health?.driver ?? '-' }}
                </dd>
              </div>
              <div>
                <dt class="text-sm text-muted">Poll</dt>
                <dd class="mt-1 truncate font-medium text-highlighted">
                  {{ config?.agent.poll_interval_secs ?? '-' }}s
                </dd>
              </div>
            </dl>
          </div>
        </UCard>

        <UPageGrid class="lg:grid-cols-5 gap-4 sm:gap-6 lg:gap-px">
          <UPageCard
            v-for="metric in metricCards"
            :key="metric.label"
            :icon="metric.icon"
            :title="metric.label"
            variant="subtle"
            :ui="{
              container: 'gap-y-1.5',
              wrapper: 'items-start',
              leading: 'p-2.5 rounded-full bg-primary/10 ring ring-inset ring-primary/25',
              title: 'font-normal text-muted text-xs uppercase'
            }"
            class="lg:rounded-none first:rounded-l-lg last:rounded-r-lg hover:z-1"
          >
            <div class="flex items-center gap-2">
              <span class="text-2xl font-semibold text-highlighted">
                {{ metric.value }}
              </span>
              <UBadge :color="metric.tone" variant="subtle" class="text-xs">
                {{ metric.tone }}
              </UBadge>
            </div>
          </UPageCard>
        </UPageGrid>

        <div class="grid gap-6 xl:grid-cols-[minmax(0,1fr)_24rem]">
          <div class="space-y-6 min-w-0">
            <UCard :ui="{ body: 'px-0! pt-0! pb-3!' }">
              <template #header>
                <div>
                  <p class="text-xs text-muted uppercase mb-1.5">
                    Telemetry history
                  </p>
                  <p class="text-3xl text-highlighted font-semibold">
                    {{ history?.points.length ?? 0 }} samples
                  </p>
                </div>
              </template>

              <HomeChart v-if="history && history.points.length > 1" :history="history.points" />
              <div v-else class="h-96 grid place-items-center text-sm text-muted">
                Waiting for history samples.
              </div>
            </UCard>

            <UCard>
              <template #header>
                <div class="flex items-center justify-between gap-3">
                  <div>
                    <p class="text-xs text-muted uppercase mb-1.5">
                      PowerChute capability
                    </p>
                    <p class="text-2xl text-highlighted font-semibold">
                      {{ settingsStats.available }}/{{ settingsStats.total }}
                    </p>
                  </div>
                  <UButton icon="i-lucide-arrow-right" color="neutral" variant="ghost" square to="/settings" />
                </div>
              </template>

              <UTable
                :data="powerSettings"
                :columns="[{
                  accessorKey: 'name',
                  header: 'Setting'
                }, {
                  accessorKey: 'target',
                  header: 'Target'
                }]"
                class="shrink-0"
              >
                <template #name-cell="{ row }">
                  <button class="text-left font-medium text-highlighted" @click="selectSetting(row.original)">
                    {{ row.original.name }}
                  </button>
                </template>
                <template #target-cell="{ row }">
                  <span class="text-muted">{{ settingValue(row.original) }}</span>
                </template>
              </UTable>
            </UCard>
          </div>

          <div class="space-y-6 min-w-0">
            <UCard>
              <template #header>
                <p class="font-semibold text-highlighted">Protection policy</p>
              </template>

              <div class="space-y-4">
                <div
                  v-for="card in protectionCards"
                  :key="card.label"
                  class="flex items-center justify-between gap-3"
                >
                  <div class="flex min-w-0 items-center gap-3">
                    <UIcon :name="card.icon" class="size-5 text-muted" />
                    <div class="min-w-0">
                      <p class="truncate text-sm font-medium text-highlighted">
                        {{ card.label }}
                      </p>
                      <p class="text-sm text-muted">
                        {{ card.current }}
                      </p>
                    </div>
                  </div>
                  <UBadge :color="card.tone" variant="soft">
                    {{ card.value }}
                  </UBadge>
                </div>
              </div>
            </UCard>

            <UCard>
              <template #header>
                <p class="font-semibold text-highlighted">UPS identity</p>
              </template>

              <dl class="space-y-3 text-sm">
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">Serial</dt>
                  <dd class="truncate text-highlighted">{{ snapshot?.serial ?? '-' }}</dd>
                </div>
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">Raw status</dt>
                  <dd class="truncate text-highlighted">{{ snapshot?.raw_status ?? '-' }}</dd>
                </div>
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">USB device</dt>
                  <dd class="truncate text-highlighted">{{ config?.ups.usb_device ?? '-' }}</dd>
                </div>
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">Serial port</dt>
                  <dd class="truncate text-highlighted">{{ config?.ups.serial_port ?? '-' }}</dd>
                </div>
              </dl>
            </UCard>

            <UCard>
              <template #header>
                <p class="font-semibold text-highlighted">API policy</p>
              </template>

              <dl class="space-y-3 text-sm">
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">Bind</dt>
                  <dd class="truncate text-highlighted">{{ config?.web.bind ?? '-' }}</dd>
                </div>
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">Token</dt>
                  <dd class="text-highlighted">{{ config?.web.token_configured ? 'configured' : 'missing' }}</dd>
                </div>
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">Writes</dt>
                  <dd class="text-highlighted">{{ config?.web.allow_writes ? 'enabled' : 'disabled' }}</dd>
                </div>
                <div class="flex justify-between gap-4">
                  <dt class="text-muted">Output shutdown</dt>
                  <dd class="text-highlighted">{{ config?.web.allow_power_off ? 'enabled' : 'disabled' }}</dd>
                </div>
              </dl>
            </UCard>
          </div>
        </div>
      </div>
    </template>
  </UDashboardPanel>
</template>
