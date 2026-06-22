<script setup lang="ts">
import type { DropdownMenuItem } from '@nuxt/ui'
import { computed } from 'vue'
import { useOpenApc } from '../composables/useOpenApc'

defineProps<{
  collapsed?: boolean
}>()

const { health, apiBaseLabel } = useOpenApc()

const app = computed(() => ({
  label: 'OpenAPC',
  avatar: {
    src: '/openapc-logo.svg',
    alt: 'OpenAPC'
  }
}))

const items = computed<DropdownMenuItem[][]>(() => {
  return [[{
    label: health.value?.status === 'ok' ? 'Backend connected' : 'Backend offline',
    icon: health.value?.status === 'ok' ? 'i-lucide-circle-check' : 'i-lucide-circle-dot-dashed',
    disabled: true
  }, {
    label: health.value?.version ? `Agent ${health.value.version}` : apiBaseLabel.value,
    icon: 'i-lucide-server',
    disabled: true
  }]]
})
</script>

<template>
  <UDropdownMenu
    :items="items"
    :content="{ align: 'center', collisionPadding: 12 }"
    :ui="{ content: collapsed ? 'w-40' : 'w-(--reka-dropdown-menu-trigger-width)' }"
  >
    <UButton
      v-bind="{
        ...app,
        label: collapsed ? undefined : app.label,
        trailingIcon: collapsed ? undefined : 'i-lucide-chevrons-up-down'
      }"
      color="neutral"
      variant="ghost"
      block
      :square="collapsed"
      class="data-[state=open]:bg-elevated"
      :class="[!collapsed && 'py-2']"
      :ui="{
        trailingIcon: 'text-dimmed'
      }"
    />
  </UDropdownMenu>
</template>
