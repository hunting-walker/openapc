<script setup lang="ts">
import { useDashboard } from '../composables/useDashboard'
import { useOpenApc } from '../composables/useOpenApc'

const { isNotificationsSlideoverOpen } = useDashboard()
const {
  notificationEvents,
  canWrite,
  eventIcon,
  eventKindLabel,
  isEventRead,
  markEventRead,
  markAllEventsRead,
  deleteEvent,
  formatTime
} = useOpenApc()
</script>

<template>
  <USlideover
    v-model:open="isNotificationsSlideoverOpen"
    title="Notifications"
  >
    <template #body>
      <div class="mb-3 flex justify-end">
        <UButton
          icon="i-lucide-mail-open"
          label="Mark all read"
          color="neutral"
          variant="ghost"
          size="sm"
          :disabled="!canWrite || notificationEvents.every(isEventRead)"
          @click="markAllEventsRead"
        />
      </div>

      <div
        v-for="event in notificationEvents"
        :key="event.id"
        class="px-3 py-2.5 rounded-md hover:bg-elevated/50 flex items-center gap-3 relative -mx-3 first:-mt-3 last:-mb-3"
        :class="isEventRead(event) ? 'opacity-70' : ''"
      >
        <RouterLink
          to="/events"
          class="min-w-0 flex flex-1 items-center gap-3"
          @click="canWrite && markEventRead(event)"
        >
          <UChip
            color="primary"
            :show="!isEventRead(event)"
            inset
          >
            <UBadge
              :color="event.severity"
              variant="soft"
              size="lg"
              square
            >
              <UIcon :name="eventIcon(event)" class="size-5" />
            </UBadge>
          </UChip>

          <div class="min-w-0 flex-1 text-sm">
            <p class="flex items-center justify-between gap-3">
              <span class="truncate text-highlighted font-medium">{{ eventKindLabel(event.kind) }}</span>

              <time
                :datetime="new Date(event.timestamp_secs * 1000).toISOString()"
                class="shrink-0 text-muted text-xs"
                v-text="formatTime(event.timestamp_secs)"
              />
            </p>

            <p class="line-clamp-2 text-dimmed">
              {{ event.message }}
            </p>
          </div>
        </RouterLink>

        <UButton
          icon="i-lucide-trash-2"
          color="neutral"
          variant="ghost"
          square
          size="sm"
          :disabled="!canWrite"
          @click="deleteEvent(event)"
        />
      </div>

      <div v-if="notificationEvents.length === 0" class="px-3 py-2.5 rounded-md text-sm text-dimmed -mx-3">
        No events recorded.
      </div>
    </template>
  </USlideover>
</template>
