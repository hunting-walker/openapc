<script setup lang="ts">
import { ref } from 'vue'
import { useDashboard } from '../composables/useDashboard'
import { useOpenApc } from '../composables/useOpenApc'

const { isNotificationsSlideoverOpen } = useDashboard()
const {
  connected,
  canWrite,
  eventsRefreshing,
  eventsError,
  eventStats,
  unreadEventCount,
  eventQuery,
  eventWindow,
  eventFilter,
  eventKindFilter,
  eventReadFilter,
  eventWindowLabel,
  displayedEvents,
  refreshEvents,
  isEventRead,
  markEventRead,
  markAllEventsRead,
  deleteEvent,
  deleteAllEvents,
  eventIcon,
  eventKindLabel,
  eventBorderClass,
  formatTime
} = useOpenApc()

const eventReadItems = [{
  label: 'All',
  value: 'all'
}, {
  label: 'Unread',
  value: 'unread'
}]

const deleteAllModalOpen = ref(false)

async function confirmDeleteAllEvents() {
  deleteAllModalOpen.value = false
  await deleteAllEvents()
}
</script>

<template>
  <UDashboardPanel id="events">
    <template #header>
      <UDashboardNavbar title="Events" :ui="{ right: 'gap-3' }">
        <template #leading>
          <UDashboardSidebarCollapse />
        </template>

        <template #right>
          <UTabs
            v-model="eventReadFilter"
            :items="eventReadItems"
            :content="false"
            size="xs"
          />

          <UTooltip text="Notifications" :shortcuts="['N']">
            <UButton
              color="neutral"
              variant="ghost"
              square
              @click="isNotificationsSlideoverOpen = true"
            >
              <UChip color="primary" inset :show="unreadEventCount > 0">
                <UIcon name="i-lucide-bell" class="size-5 shrink-0" />
              </UChip>
            </UButton>
          </UTooltip>

          <UButton
            icon="i-lucide-refresh-cw"
            color="neutral"
            variant="ghost"
            square
            :loading="eventsRefreshing"
            :disabled="!connected"
            @click="refreshEvents({ manual: true })"
          />
        </template>
      </UDashboardNavbar>

      <UDashboardToolbar>
        <template #left>
          <UInput
            v-model="eventQuery"
            icon="i-lucide-search"
            placeholder="Search events"
            class="w-64"
          />
        </template>

        <template #right>
          <USelect
            v-model="eventWindow"
            :items="[
              { label: 'Last hour', value: '1h' },
              { label: 'Last 6 hours', value: '6h' },
              { label: 'Last 24 hours', value: '24h' },
              { label: 'Last 7 days', value: '7d' },
              { label: 'All retained', value: 'all' }
            ]"
            class="w-36"
          />
          <USelect
            v-model="eventFilter"
            :items="[
              { label: 'All events', value: 'all' },
              { label: 'Needs attention', value: 'attention' },
              { label: 'Errors', value: 'error' },
              { label: 'Warnings', value: 'warning' },
              { label: 'Recovered', value: 'success' },
              { label: 'Info', value: 'neutral' }
            ]"
            class="w-40"
          />
          <USelect
            v-model="eventKindFilter"
            :items="[
              { label: 'All types', value: 'all' },
              { label: 'Power state', value: 'power' },
              { label: 'Battery', value: 'battery' },
              { label: 'Runtime', value: 'runtime' },
              { label: 'Output load', value: 'load' },
              { label: 'Shutdown', value: 'shutdown' },
              { label: 'Communication', value: 'communication' },
              { label: 'Info', value: 'info' }
            ]"
            class="w-40"
          />
        </template>
      </UDashboardToolbar>
    </template>

    <template #body>
      <div class="space-y-6">
        <UPageGrid class="lg:grid-cols-4 gap-4 sm:gap-6 lg:gap-px">
          <UPageCard
            icon="i-lucide-list"
            title="Total"
            variant="subtle"
            :ui="{
              container: 'gap-y-1.5',
              wrapper: 'items-start',
              leading: 'p-2.5 rounded-full bg-primary/10 ring ring-inset ring-primary/25',
              title: 'font-normal text-muted text-xs uppercase'
            }"
            class="lg:rounded-none first:rounded-l-lg"
          >
            <p class="text-2xl font-semibold text-highlighted">
              {{ eventStats.total }}
            </p>
          </UPageCard>
          <UPageCard
            icon="i-lucide-mail"
            title="Unread"
            variant="subtle"
            :ui="{
              container: 'gap-y-1.5',
              wrapper: 'items-start',
              leading: 'p-2.5 rounded-full bg-primary/10 ring ring-inset ring-primary/25',
              title: 'font-normal text-muted text-xs uppercase'
            }"
            class="lg:rounded-none"
          >
            <p class="text-2xl font-semibold text-highlighted">
              {{ eventStats.unread }}
            </p>
          </UPageCard>
          <UPageCard
            icon="i-lucide-circle-alert"
            title="Errors"
            variant="subtle"
            :ui="{
              container: 'gap-y-1.5',
              wrapper: 'items-start',
              leading: 'p-2.5 rounded-full bg-primary/10 ring ring-inset ring-primary/25',
              title: 'font-normal text-muted text-xs uppercase'
            }"
            class="lg:rounded-none"
          >
            <p class="text-2xl font-semibold text-highlighted">
              {{ eventStats.errors }}
            </p>
          </UPageCard>
          <UPageCard
            icon="i-lucide-clock"
            title="Latest"
            variant="subtle"
            :ui="{
              container: 'gap-y-1.5',
              wrapper: 'items-start',
              leading: 'p-2.5 rounded-full bg-primary/10 ring ring-inset ring-primary/25',
              title: 'font-normal text-muted text-xs uppercase'
            }"
            class="lg:rounded-none last:rounded-r-lg"
          >
            <p class="text-2xl font-semibold text-highlighted truncate">
              {{ eventStats.last }}
            </p>
          </UPageCard>
        </UPageGrid>

        <UAlert
          v-if="eventsError"
          color="warning"
          variant="soft"
          icon="i-lucide-triangle-alert"
          :title="eventsError"
        />

        <UCard :ui="{ body: 'p-0 sm:p-0' }">
          <template #header>
            <div class="flex flex-wrap items-center justify-between gap-3">
              <div>
                <p class="font-semibold text-highlighted">
                  Event log
                </p>
                <p class="text-sm text-muted">
                  {{ displayedEvents.length }} shown · {{ eventWindowLabel }}
                </p>
              </div>
              <div class="flex flex-wrap items-center gap-2">
                <UButton
                  icon="i-lucide-mail-open"
                  label="Mark all read"
                  color="neutral"
                  variant="ghost"
                  :disabled="!canWrite || eventStats.unread === 0"
                  @click="markAllEventsRead"
                />
                <UButton
                  icon="i-lucide-trash-2"
                  label="Delete all"
                  color="error"
                  variant="ghost"
                  :disabled="!canWrite || eventStats.total === 0"
                  @click="deleteAllModalOpen = true"
                />
              </div>
            </div>
          </template>

          <div v-if="displayedEvents.length === 0" class="grid min-h-52 place-items-center p-8 text-center">
            <div class="space-y-2">
              <UIcon name="i-lucide-bell" class="mx-auto size-10 text-dimmed" />
              <div class="font-medium text-highlighted">
                No events
              </div>
              <div class="text-sm text-muted">
                Events appear after the agent records power, runtime, shutdown, or communication changes.
              </div>
            </div>
          </div>

          <div v-else class="divide-y divide-default">
            <article
              v-for="event in displayedEvents"
              :key="event.id"
              class="grid grid-cols-[auto_minmax(0,1fr)_auto] gap-4 border-l-2 p-4 transition-colors"
              :class="[eventBorderClass(event), isEventRead(event) ? 'opacity-70' : '']"
            >
              <UBadge
                :color="event.severity"
                variant="soft"
                size="lg"
                square
              >
                <UIcon :name="eventIcon(event)" class="size-5" />
              </UBadge>
              <div class="min-w-0">
                <div class="flex flex-wrap items-center gap-x-3 gap-y-1">
                  <h3 class="font-semibold text-highlighted">
                    {{ eventKindLabel(event.kind) }}
                  </h3>
                  <UBadge v-if="!isEventRead(event)" color="primary" variant="subtle">
                    unread
                  </UBadge>
                  <UBadge :color="event.severity" variant="subtle">
                    {{ event.severity }}
                  </UBadge>
                  <time class="text-xs text-muted">
                    {{ formatTime(event.timestamp_secs) }}
                  </time>
                </div>
                <p class="mt-1 text-sm text-toned break-words">
                  {{ event.message }}
                </p>
              </div>
              <div class="flex items-start gap-1">
                <UTooltip :text="isEventRead(event) ? 'Mark unread' : 'Mark read'">
                  <UButton
                    :icon="isEventRead(event) ? 'i-lucide-mail' : 'i-lucide-mail-open'"
                    color="neutral"
                    variant="ghost"
                    square
                    :disabled="!canWrite"
                    @click="markEventRead(event, !isEventRead(event))"
                  />
                </UTooltip>
                <UTooltip text="Delete">
                  <UButton
                    icon="i-lucide-trash-2"
                    color="error"
                    variant="ghost"
                    square
                    :disabled="!canWrite"
                    @click="deleteEvent(event)"
                  />
                </UTooltip>
              </div>
            </article>
          </div>
        </UCard>
      </div>

      <UModal
        v-model:open="deleteAllModalOpen"
        title="Delete all events"
        description="This permanently clears all persisted server event and audit history."
      >
        <template #body>
          <p class="text-sm text-toned">
            Are you sure you want to delete all {{ eventStats.total }} persisted server events? This action cannot be undone.
          </p>
        </template>
        <template #footer>
          <div class="flex justify-end gap-2">
            <UButton
              color="neutral"
              variant="ghost"
              @click="deleteAllModalOpen = false"
            >
              Cancel
            </UButton>
            <UButton
              color="error"
              icon="i-lucide-trash-2"
              @click="confirmDeleteAllEvents"
            >
              Delete all
            </UButton>
          </div>
        </template>
      </UModal>
    </template>
  </UDashboardPanel>
</template>
