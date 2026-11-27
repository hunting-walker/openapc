<script setup lang="ts">
import { h, onMounted, resolveComponent, watch } from 'vue'
import type { TableColumn } from '@nuxt/ui'
import { useOpenApc } from '../../composables/useOpenApc'
import type { SettingResponse } from '../../types/openapc'

const UBadge = resolveComponent('UBadge')

const {
  connected,
  isActionPending,
  powerChuteUnavailableReason,
  settingsQuery,
  selectedSettingDomain,
  settingsFilter,
  settingsSort,
  settingsSortDesc,
  visibleSettingDomainCards,
  filteredSettings,
  settingsStats,
  hasActiveSettingsFilters,
  settingDrafts,
  canWriteSetting,
  settingOptions,
  settingInputAttrs,
  settingRangeLabel,
  settingLabel,
  settingDescription,
  settingValue,
  settingAccessLabel,
  settingAccessColor,
  settingAvailabilityColor,
  domainMeta,
  settingOpenApcItems,
  formatOpenApcCapability,
  ensureSettings,
  selectSetting,
  resetSettingsFilters,
  writeSetting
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

const columns: TableColumn<SettingResponse>[] = [{
  accessorKey: 'name',
  header: 'Setting'
}, {
  accessorKey: 'domain',
  header: 'Domain',
  cell: ({ row }) => domainMeta(row.original.domain).label
}, {
  accessorKey: 'value',
  header: 'Value',
  cell: ({ row }) => h(UBadge, {
    color: settingAvailabilityColor(row.original),
    variant: 'soft'
  }, () => settingValue(row.original))
}, {
  accessorKey: 'access',
  header: 'Access',
  cell: ({ row }) => h(UBadge, {
    color: settingAccessColor(row.original),
    variant: 'soft'
  }, () => settingAccessLabel(row.original))
}]
</script>

<template>
  <div>
    <UPageCard
      title="PowerChute browser"
      description="Search the full PowerChute HID capability map, including unavailable settings."
      variant="naked"
      orientation="horizontal"
      class="mb-4"
    >
      <UBadge color="neutral" variant="subtle" class="w-fit lg:ms-auto">
        {{ filteredSettings.length }} of {{ settingsStats.total }}
      </UBadge>
    </UPageCard>

    <UAlert
      v-if="powerChuteUnavailableReason"
      color="neutral"
      variant="soft"
      icon="i-lucide-info"
      :title="powerChuteUnavailableReason"
      class="mb-4"
    />

    <UPageCard
      variant="subtle"
      :ui="{ container: 'p-0 sm:p-0 gap-y-0', wrapper: 'items-stretch', header: 'p-4 mb-0 border-b border-default' }"
    >
      <template #header>
        <div class="mb-3">
          <p class="font-semibold text-highlighted">
            PowerChute HID settings
          </p>
          <p class="text-sm text-muted">
            Native UPS capability points exposed by the PowerChute-compatible model.
          </p>
        </div>
        <div class="flex flex-wrap items-center gap-2">
          <UInput
            v-model="settingsQuery"
            icon="i-lucide-search"
            placeholder="Search settings"
            class="min-w-56 flex-1"
          />
          <USelect
            v-model="selectedSettingDomain"
            :items="[
              { label: 'All domains', value: 'all' },
              ...visibleSettingDomainCards.map(domain => ({ label: domain.label, value: domain.id }))
            ]"
            class="w-44"
          />
          <USelect
            v-model="settingsFilter"
            :items="[
              { label: 'All status', value: 'all' },
              { label: 'Available', value: 'available' },
              { label: 'Writable', value: 'writable' },
              { label: 'Commands', value: 'command' },
              { label: 'Unavailable', value: 'unavailable' }
            ]"
            class="w-40"
          />
          <USelect
            v-model="settingsSort"
            :items="[
              { label: 'Sort by domain', value: 'domain' },
              { label: 'Sort by name', value: 'name' },
              { label: 'Sort by access', value: 'access' },
              { label: 'Sort by value', value: 'value' }
            ]"
            class="w-44"
          />
          <UButton
            :icon="settingsSortDesc ? 'i-lucide-arrow-down' : 'i-lucide-arrow-up'"
            color="neutral"
            variant="soft"
            square
            @click="settingsSortDesc = !settingsSortDesc"
          />
          <UButton
            icon="i-lucide-rotate-ccw"
            label="Reset"
            color="neutral"
            variant="ghost"
            :disabled="!hasActiveSettingsFilters"
            @click="resetSettingsFilters"
          />
        </div>
      </template>

      <UTable
        :data="filteredSettings"
        :columns="columns"
        :ui="{
          root: 'overflow-x-hidden',
          base: 'w-full table-fixed border-separate border-spacing-0',
          thead: '[&>tr]:bg-elevated/50 [&>tr]:after:content-none',
          tbody: '[&>tr]:last:[&>td]:border-b-0',
          th: 'first:rounded-l-lg last:rounded-r-lg border-y border-default first:border-l last:border-r',
          td: 'border-b border-default align-top whitespace-normal break-words'
        }"
      >
        <template #name-cell="{ row }">
          <button class="min-w-0 text-left" @click="selectSetting(row.original)">
            <span class="block break-words font-medium text-highlighted">
              {{ settingLabel(row.original) }}
            </span>
            <span class="block break-words text-sm text-muted">
              {{ settingDescription(row.original) }}
            </span>
            <span class="block break-all text-xs text-dimmed">
              {{ row.original.name }} · {{ settingOpenApcItems(row.original).map(formatOpenApcCapability).join(', ') }}
            </span>
            <span v-if="!row.original.available" class="mt-1 flex items-center gap-1 text-xs text-warning">
              <UIcon name="i-lucide-triangle-alert" class="size-3.5 shrink-0" />
              <span class="break-words">{{ row.original.error ?? 'Not exposed by this UPS' }}</span>
            </span>
          </button>
        </template>

        <template #value-cell="{ row }">
          <div class="flex min-w-0 flex-wrap items-center gap-2">
            <template v-if="row.original.access !== 'read' && row.original.available">
              <USelect
                v-if="settingOptions(row.original).length"
                v-model="settingDrafts[row.original.name]"
                :items="settingOptions(row.original)"
                value-key="value"
                label-key="label"
                class="min-w-0 flex-1"
                :disabled="!canWriteSetting(row.original)"
              />
              <UInput
                v-else
                v-model="settingDrafts[row.original.name]"
                v-bind="settingInputAttrs(row.original)"
                class="min-w-0 flex-1"
                :disabled="!canWriteSetting(row.original)"
              />
              <UBadge v-if="settingRangeLabel(row.original)" color="neutral" variant="subtle">
                {{ settingRangeLabel(row.original) }}
              </UBadge>
              <UButton
                icon="i-lucide-save"
                color="neutral"
                variant="ghost"
                square
                :disabled="!canWriteSetting(row.original)"
                :loading="isActionPending(`setting:${row.original.name}`)"
                @click="writeSetting(row.original)"
              />
            </template>
            <UBadge v-else-if="!row.original.available" color="warning" variant="subtle">
              Unavailable
            </UBadge>
            <UBadge v-else :color="settingAvailabilityColor(row.original)" variant="soft">
              {{ settingValue(row.original) }}
            </UBadge>
          </div>
        </template>

        <template #access-cell="{ row }">
          <div class="flex flex-wrap items-center gap-2">
            <UBadge :color="settingAccessColor(row.original)" variant="soft">
              {{ settingAccessLabel(row.original) }}
            </UBadge>
            <UBadge v-if="!row.original.available" color="warning" variant="soft">
              Missing
            </UBadge>
          </div>
        </template>
      </UTable>

      <div v-if="filteredSettings.length === 0" class="grid min-h-40 place-items-center p-8 text-center">
        <div class="space-y-2">
          <UIcon name="i-lucide-search-x" class="mx-auto size-8 text-dimmed" />
          <div class="font-medium text-highlighted">
            No settings match the current filters
          </div>
        </div>
      </div>
    </UPageCard>
  </div>
</template>
