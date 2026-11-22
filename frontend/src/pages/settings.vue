<script setup lang="ts">
import { computed } from 'vue'
import { useRoute } from 'vue-router'
import type { NavigationMenuItem } from '@nuxt/ui'

const route = useRoute()

const bodyClass = computed(() => [
  'flex flex-col gap-4 sm:gap-6 lg:gap-10 w-full mx-auto',
  route.path === '/settings/browser' ? 'lg:max-w-6xl' : 'lg:max-w-3xl'
])

const links = [[{
  label: 'General',
  icon: 'i-lucide-sliders-horizontal',
  to: '/settings',
  exact: true
}, {
  label: 'Notifications',
  icon: 'i-lucide-bell',
  to: '/settings/notifications'
}, {
  label: 'Controls',
  icon: 'i-lucide-square-activity',
  to: '/settings/controls'
}, {
  label: 'Browser',
  icon: 'i-lucide-list-filter',
  to: '/settings/browser'
}]] satisfies NavigationMenuItem[][]
</script>

<template>
  <UDashboardPanel id="settings" :ui="{ body: 'lg:py-12' }">
    <template #header>
      <UDashboardNavbar title="Settings">
        <template #leading>
          <UDashboardSidebarCollapse />
        </template>
      </UDashboardNavbar>

      <UDashboardToolbar>
        <!-- NOTE: The `-mx-1` class is used to align with the `DashboardSidebarCollapse` button here. -->
        <UNavigationMenu :items="links" highlight class="-mx-1 flex-1" />
      </UDashboardToolbar>
    </template>

    <template #body>
      <div :class="bodyClass">
        <RouterView />
      </div>
    </template>
  </UDashboardPanel>
</template>
