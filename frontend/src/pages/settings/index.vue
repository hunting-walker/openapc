<script setup lang="ts">
import { useRouter } from 'vue-router'
import { useOpenApc } from '../../composables/useOpenApc'
import type { SettingSubset } from '../../composables/useOpenApc'

const router = useRouter()
const {
  loading,
  settingsError,
  settingsCapabilityRows,
  visibleSettingSubsetCards,
  visibleSettingDomainCards,
  refreshSettings,
  openSettingsSubset,
  openSettingsDomain
} = useOpenApc()

function browseSubset(subset: SettingSubset) {
  openSettingsSubset(subset)
  void router.push('/settings/browser')
}

function browseDomain(domain: string) {
  openSettingsDomain(domain)
  void router.push('/settings/browser')
}
</script>

<template>
  <div>
    <UPageCard
      title="PowerChute model"
      description="UPS HID capabilities mapped to OpenAPC behavior."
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
        @click="refreshSettings"
      />
    </UPageCard>

    <UAlert
      v-if="settingsError"
      color="warning"
      variant="soft"
      icon="i-lucide-triangle-alert"
      :title="settingsError"
      class="mb-4"
    />

    <UPageCard variant="subtle" :ui="{ container: 'divide-y divide-default' }">
      <UFormField
        v-for="row in settingsCapabilityRows"
        :key="row.name"
        :name="row.name"
        :label="row.label"
        :description="row.description"
        class="flex max-sm:flex-col justify-between items-start gap-4"
      >
        <UBadge :color="row.color" variant="soft">
          {{ row.value }}
        </UBadge>
      </UFormField>
    </UPageCard>

    <UPageCard
      title="PowerChute subsets"
      description="Operator-focused views across native UPS HID domains."
      variant="naked"
      class="mb-4 mt-8"
    />

    <UPageCard variant="subtle" :ui="{ container: 'divide-y divide-default' }">
      <UFormField
        v-for="subset in visibleSettingSubsetCards"
        :key="subset.id"
        :name="subset.id"
        :label="subset.label"
        :description="subset.description"
        class="flex max-sm:flex-col justify-between items-start gap-4"
      >
        <div class="flex flex-wrap items-center justify-end gap-2">
          <UBadge color="neutral" variant="subtle">
            {{ subset.total }}
          </UBadge>
          <UBadge v-if="subset.available" color="success" variant="soft">
            {{ subset.available }} available
          </UBadge>
          <UBadge v-if="subset.writable" color="primary" variant="soft">
            {{ subset.writable }} writable
          </UBadge>
          <UButton
            icon="i-lucide-arrow-right"
            color="neutral"
            variant="ghost"
            square
            @click="browseSubset(subset.id)"
          />
        </div>
      </UFormField>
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
