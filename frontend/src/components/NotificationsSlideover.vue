<script setup lang="ts">
import { useDashboard } from '../composables/useDashboard'
import { useOpenApc } from '../composables/useOpenApc'

const { isNotificationsSlideoverOpen } = useDashboard()
const { displayedEvents, eventIcon, eventKindLabel, formatTime } = useOpenApc()
</script>

<template>
  <USlideover
    v-model:open="isNotificationsSlideoverOpen"
    title="Notifications"
  >
    <template #body>
      <RouterLink
        v-for="event in displayedEvents.slice(0, 20)"
        :key="`${event.timestamp_secs}-${event.kind}-${event.message}`"
        to="/events"
        class="px-3 py-2.5 rounded-md hover:bg-elevated/50 flex items-center gap-3 relative -mx-3 first:-mt-3 last:-mb-3"
      >
        <UChip
          color="error"
          :show="event.severity === 'error' || event.severity === 'warning'"
          inset
        >
          <UAvatar :icon="eventIcon(event)" size="md" />
        </UChip>

        <div class="text-sm flex-1">
          <p class="flex items-center justify-between">
            <span class="text-highlighted font-medium">{{ eventKindLabel(event.kind) }}</span>

            <time
              :datetime="new Date(event.timestamp_secs * 1000).toISOString()"
              class="text-muted text-xs"
              v-text="formatTime(event.timestamp_secs)"
            />
          </p>

          <p class="text-dimmed">
            {{ event.message }}
          </p>
        </div>
      </RouterLink>

      <div v-if="displayedEvents.length === 0" class="px-3 py-2.5 rounded-md text-sm text-dimmed -mx-3">
        No events recorded.
      </div>
    </template>
  </USlideover>
</template>
