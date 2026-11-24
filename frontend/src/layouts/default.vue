<script setup lang="ts">
import { computed, ref } from 'vue'
import type { NavigationMenuItem } from '@nuxt/ui'
import type { CommandPaletteItem } from '@nuxt/ui'
import { useOpenApc } from '../composables/useOpenApc'

const {
  connected,
  tokenDraft,
  rememberKey,
  apiBaseDraft,
  authSession,
  canWrite,
  canPowerOff,
  unreadEventCount,
  connecting,
  manualRefreshing,
  error,
  connect,
  refreshAll
} = useOpenApc()

const open = ref(false)
const canRead = computed(() => authSession.value?.can_read ?? false)

const keyAccessLabel = computed(() => {
  switch (authSession.value?.access) {
    case 'power-off':
      return 'Power control'
    case 'write':
      return 'Read and write'
    default:
      return 'Read only'
  }
})

const links = computed<NavigationMenuItem[][]>(() => [[{
  label: 'Dashboard',
  icon: 'i-lucide-layout-dashboard',
  to: '/',
  onSelect: () => {
    open.value = false
  }
}, {
  label: 'Events',
  icon: 'i-lucide-bell-ring',
  to: '/events',
  badge: unreadEventCount.value > 0 ? unreadEventCount.value.toString() : undefined,
  onSelect: () => {
    open.value = false
  }
}, {
  label: 'Settings',
  icon: 'i-lucide-sliders-horizontal',
  to: '/settings',
  defaultOpen: true,
  type: 'trigger',
  children: [{
    label: 'General',
    to: '/settings',
    exact: true,
    onSelect: () => {
      open.value = false
    }
  }, {
    label: 'Notifications',
    to: '/settings/notifications',
    onSelect: () => {
      open.value = false
    }
  }, {
    label: 'UPS tuning',
    to: '/settings/controls',
    onSelect: () => {
      open.value = false
    }
  }, {
    label: 'Browser',
    to: '/settings/browser',
    onSelect: () => {
      open.value = false
    }
  }]
}, {
  label: 'Controls',
  icon: 'i-lucide-power',
  to: '/controls',
  onSelect: () => {
    open.value = false
  }
}], [{
  label: connected.value ? 'Refresh' : 'Connect',
  icon: 'i-lucide-refresh-cw',
  disabled: manualRefreshing.value,
  onSelect: () => {
    if (connected.value) {
      void refreshAll({ manual: true })
    }
  }
}, {
  label: authSession.value
    ? `${authSession.value.key_name} · ${keyAccessLabel.value}`
    : 'Key access',
  icon: 'i-lucide-shield-check',
  type: 'trigger',
  children: [{
    label: 'Read access',
    icon: canRead.value ? 'i-lucide-circle-check' : 'i-lucide-circle-minus',
    badge: canRead.value ? 'Allowed' : 'Blocked',
    disabled: true
  }, {
    label: 'Write access',
    icon: canWrite.value ? 'i-lucide-circle-check' : 'i-lucide-circle-minus',
    badge: canWrite.value ? 'Allowed' : 'Blocked',
    disabled: true
  }, {
    label: 'UPS shutdown',
    icon: canPowerOff.value ? 'i-lucide-circle-check' : 'i-lucide-circle-minus',
    badge: canPowerOff.value ? 'Allowed' : 'Blocked',
    disabled: true
  }]
}]])

const groups = computed(() => [{
  id: 'links',
  label: 'Go to',
  items: links.value.flat().map((item): CommandPaletteItem => ({
    label: item.label,
    icon: item.icon,
    to: item.to,
    disabled: item.disabled,
    onSelect: item.onSelect
  }))
}])
</script>

<template>
  <main v-if="!connected" class="min-h-screen bg-default">
    <div class="mx-auto flex min-h-screen w-full max-w-md flex-col justify-center px-6 py-12">
      <div class="mb-8 flex items-center gap-3">
        <UAvatar src="/openapc-logo.svg" alt="OpenAPC" size="lg" />
        <div>
          <h1 class="text-xl font-semibold text-highlighted">
            OpenAPC
          </h1>
          <p class="text-sm text-muted">
            Local UPS dashboard
          </p>
        </div>
      </div>

      <UCard>
        <form class="space-y-4" @submit.prevent="connect">
          <UFormField label="API base">
            <UInput v-model="apiBaseDraft" placeholder="same origin" icon="i-lucide-server" />
          </UFormField>

          <UFormField label="Bearer token">
            <UInput
              v-model="tokenDraft"
              type="password"
              icon="i-lucide-key-round"
              autofocus
            />
          </UFormField>

          <UCheckbox v-model="rememberKey" label="Remember key on this device" />

          <UAlert
            v-if="error"
            color="error"
            variant="soft"
            icon="i-lucide-circle-alert"
            :title="error"
          />

          <UButton
            type="submit"
            block
            icon="i-lucide-log-in"
            :loading="connecting"
          >
            Connect
          </UButton>
        </form>
      </UCard>
    </div>
  </main>

  <UDashboardGroup v-else unit="rem" storage="local">
    <UDashboardSidebar
      id="default"
      v-model:open="open"
      collapsible
      resizable
      class="bg-elevated/25"
      :ui="{ footer: 'lg:border-t lg:border-default' }"
    >
      <template #header="{ collapsed }">
        <TeamsMenu :collapsed="collapsed" />
      </template>

      <template #default="{ collapsed }">
        <UDashboardSearchButton :collapsed="collapsed" class="bg-transparent ring-default" />

        <UNavigationMenu
          :collapsed="collapsed"
          :items="links[0]"
          orientation="vertical"
          tooltip
          popover
        />

        <UNavigationMenu
          :collapsed="collapsed"
          :items="links[1]"
          orientation="vertical"
          tooltip
          popover
          class="mt-auto"
        />
      </template>

      <template #footer="{ collapsed }">
        <UserMenu :collapsed="collapsed" />
      </template>
    </UDashboardSidebar>

    <UDashboardSearch :groups="groups" />

    <RouterView />

    <NotificationsSlideover />
  </UDashboardGroup>
</template>
