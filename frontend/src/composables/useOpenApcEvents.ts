import { computed, ref, watch } from 'vue'
import type { ComputedRef, Ref } from 'vue'

import type { OpenApcApi } from '../api'
import type {
  EventActionResponse,
  EventResponse,
  EventsResponse,
  StreamEventsPayload
} from '../types/openapc'
import { errorMessage, eventKindMatchesFilter, formatTime } from '../utils/openapc'
import type { EventKindFilter } from '../utils/openapc'

export type EventFilter = 'all' | 'attention' | 'error' | 'warning' | 'success' | 'neutral'
export type EventWindow = 'all' | '1h' | '6h' | '24h' | '7d'
export type EventReadFilter = 'all' | 'unread' | 'read'

export function useOpenApcEvents(
  client: ComputedRef<OpenApcApi>,
  canWrite: ComputedRef<boolean>,
  nowSecs?: Ref<number>
) {
  const clockSecs = nowSecs ?? ref(Math.floor(Date.now() / 1000))
  const events = ref<EventResponse[]>([])
  const eventsError = ref('')
  const eventsRefreshing = ref(false)
  const eventFilter = ref<EventFilter>('all')
  const eventWindow = ref<EventWindow>('24h')
  const eventKindFilter = ref<EventKindFilter>('all')
  const eventReadFilter = ref<EventReadFilter>('all')
  const eventQuery = ref('')

  watch(eventWindow, () => {
    clockSecs.value = Math.floor(Date.now() / 1000)
  })

  const unreadEventCount = computed(() => events.value.filter(event => !event.read).length)
  const eventSinceSecs = computed(() => {
    const now = clockSecs.value
    switch (eventWindow.value) {
      case '1h':
        return now - 3600
      case '6h':
        return now - 6 * 3600
      case '24h':
        return now - 24 * 3600
      case '7d':
        return now - 7 * 24 * 3600
      default:
        return null
    }
  })
  const eventWindowLabel = computed(() => {
    switch (eventWindow.value) {
      case '1h':
        return 'Last hour'
      case '6h':
        return 'Last 6 hours'
      case '24h':
        return 'Last 24 hours'
      case '7d':
        return 'Last 7 days'
      default:
        return 'All retained'
    }
  })
  const windowedEvents = computed(() => {
    if (eventSinceSecs.value == null) {
      return events.value
    }
    return events.value.filter(event => event.timestamp_secs >= eventSinceSecs.value!)
  })
  const filteredEvents = computed(() => {
    const query = eventQuery.value.trim().toLowerCase()
    return windowedEvents.value.filter((event) => {
      const matchesSeverity = eventFilter.value === 'all'
        || (eventFilter.value === 'attention' && (event.severity === 'error' || event.severity === 'warning'))
        || event.severity === eventFilter.value
      const matchesKind = eventKindMatchesFilter(event, eventKindFilter.value)
      const matchesRead = eventReadFilter.value === 'all'
        || (eventReadFilter.value === 'read' && event.read)
        || (eventReadFilter.value === 'unread' && !event.read)
      const matchesQuery = !query
        || event.kind.toLowerCase().includes(query)
        || event.message.toLowerCase().includes(query)
      return matchesSeverity && matchesKind && matchesRead && matchesQuery
    })
  })
  const eventStats = computed(() => {
    const total = windowedEvents.value.length
    const unread = windowedEvents.value.filter(event => !event.read).length
    const errors = windowedEvents.value.filter(event => event.severity === 'error').length
    const warnings = windowedEvents.value.filter(event => event.severity === 'warning').length
    const last = windowedEvents.value.length > 0
      ? windowedEvents.value[windowedEvents.value.length - 1]
      : null
    return {
      total,
      unread,
      attention: errors + warnings,
      errors,
      last: last ? formatTime(last.timestamp_secs) : '-'
    }
  })
  const displayedEvents = computed(() => [...filteredEvents.value].reverse())
  const notificationEvents = computed(() => [...events.value].reverse().slice(0, 20))

  async function refreshEvents(options?: { manual?: boolean }) {
    if (options?.manual) {
      eventsRefreshing.value = true
    }
    const requestClient = client.value
    try {
      const params = new URLSearchParams({ limit: '500' })
      const response = await requestClient.get<EventsResponse>(`/api/v1/events?${params}`)
      if (client.value !== requestClient) {
        return
      }
      events.value = response.events
      clockSecs.value = Math.floor(Date.now() / 1000)
      eventsError.value = ''
    } catch (err) {
      if (client.value !== requestClient) {
        return
      }
      eventsError.value = errorMessage(err)
    } finally {
      if (options?.manual) {
        eventsRefreshing.value = false
      }
    }
  }

  function applyStreamEvent(payload: StreamEventsPayload) {
    clockSecs.value = Math.floor(Date.now() / 1000)
    switch (payload.kind) {
      case 'added': {
        if (events.value.some(item => item.id === payload.event.id)) {
          return
        }
        const next = [...events.value, payload.event]
        events.value = next.length > 500 ? next.slice(next.length - 500) : next
        break
      }
      case 'read_changed':
        events.value = events.value.map(item =>
          item.id === payload.id ? { ...item, read: payload.read } : item
        )
        break
      case 'all_read':
        events.value = events.value.map(event => ({ ...event, read: true }))
        break
      case 'deleted':
        events.value = events.value.filter(item => item.id !== payload.id)
        break
      case 'cleared':
        events.value = []
        break
    }
  }

  function eventId(event: EventResponse): string {
    return event.id
  }

  function isEventRead(event: EventResponse): boolean {
    return event.read
  }

  async function markEventRead(event: EventResponse, read = true) {
    if (!canWrite.value) {
      return
    }
    const requestClient = client.value
    eventsError.value = ''
    try {
      await requestClient.put<EventActionResponse>(
        `/api/v1/events/${encodeURIComponent(event.id)}`,
        { read }
      )
      if (client.value !== requestClient) {
        return
      }
      events.value = events.value.map(item => item.id === event.id ? { ...item, read } : item)
    } catch (err) {
      if (client.value !== requestClient) {
        return
      }
      eventsError.value = errorMessage(err)
    }
  }

  async function markAllEventsRead() {
    if (!canWrite.value) {
      return
    }
    const requestClient = client.value
    eventsError.value = ''
    try {
      await requestClient.post<EventActionResponse>('/api/v1/events/read')
      if (client.value !== requestClient) {
        return
      }
      events.value = events.value.map(event => ({ ...event, read: true }))
    } catch (err) {
      if (client.value !== requestClient) {
        return
      }
      eventsError.value = errorMessage(err)
    }
  }

  async function deleteEvent(event: EventResponse) {
    if (!canWrite.value) {
      return
    }
    const requestClient = client.value
    eventsError.value = ''
    try {
      await requestClient.delete<EventActionResponse>(`/api/v1/events/${encodeURIComponent(event.id)}`)
      if (client.value !== requestClient) {
        return
      }
      events.value = events.value.filter(item => item.id !== event.id)
    } catch (err) {
      if (client.value !== requestClient) {
        return
      }
      eventsError.value = errorMessage(err)
    }
  }

  async function deleteAllEvents() {
    if (!canWrite.value) {
      return
    }
    const requestClient = client.value
    eventsError.value = ''
    try {
      await requestClient.delete<EventActionResponse>('/api/v1/events')
      if (client.value !== requestClient) {
        return
      }
      events.value = []
    } catch (err) {
      if (client.value !== requestClient) {
        return
      }
      eventsError.value = errorMessage(err)
    }
  }

  return {
    events,
    eventsError,
    eventsRefreshing,
    eventFilter,
    eventWindow,
    eventKindFilter,
    eventReadFilter,
    eventQuery,
    unreadEventCount,
    eventWindowLabel,
    eventStats,
    displayedEvents,
    notificationEvents,
    refreshEvents,
    applyStreamEvent,
    eventId,
    isEventRead,
    markEventRead,
    markAllEventsRead,
    deleteEvent,
    deleteAllEvents
  }
}
