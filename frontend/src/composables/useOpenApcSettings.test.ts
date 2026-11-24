import { computed, ref } from 'vue'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { OpenApcApi } from '../api'
import type {
  ConfigResponse,
  GeneralConfigSettingResponse,
  SettingResponse,
  UpsSnapshot
} from '../types/openapc'
import { useOpenApcSettings } from './useOpenApcSettings'

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('useOpenApcSettings', () => {
  it('keeps setting statistics, domain filters, and labels together', () => {
    const { store } = createStore()
    store.settings.value = [
      setting({ name: 'BATTERY_CAPACITY', domain: 'battery', available: true }),
      setting({
        name: 'APCGENERAL_APC_SHUTDOWN_AFTER_DELAY',
        domain: 'power-control',
        access: 'command',
        available: false
      })
    ]

    expect(store.settingsStats.value).toMatchObject({
      total: 2,
      available: 1,
      commands: 1,
      powerControl: 1,
      unavailable: 1
    })
    expect(store.settingLabel(store.settings.value[0]!)).toBe('Battery capacity')

    store.selectedSettingDomain.value = 'battery'
    expect(store.filteredSettings.value.map(item => item.name)).toEqual(['BATTERY_CAPACITY'])
    expect(store.hasActiveSettingsFilters.value).toBe(true)
  })

  it('preserves edited general configuration drafts across refreshes', () => {
    const { store } = createStore()
    const initial = generalSetting('15')
    store.replaceGeneralConfigSettings([initial])
    expect(store.generalConfigDrafts.value[initial.name]).toBe('15')

    store.generalConfigDrafts.value[initial.name] = '20'
    store.replaceGeneralConfigSettings([generalSetting('25')])

    expect(store.generalConfigSettings.value[0]?.value).toBe('25')
    expect(store.generalConfigDrafts.value[initial.name]).toBe('20')

    // Force reload overwrites even dirty drafts
    store.replaceGeneralConfigSettings([generalSetting('30')], { force: true })
    expect(store.generalConfigDrafts.value[initial.name]).toBe('30')
  })

  it('auto-updates clean drafts when server values change', () => {
    const { store } = createStore()
    const initial = generalSetting('15')
    store.replaceGeneralConfigSettings([initial])
    expect(store.generalConfigDrafts.value[initial.name]).toBe('15')

    store.replaceGeneralConfigSettings([generalSetting('18')])
    expect(store.generalConfigDrafts.value[initial.name]).toBe('18')
  })

  it('includes APC_TEST_SCHEDULE in highlightedSettings and handles non-USB 404 calmly', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(
      new Response(JSON.stringify({
        error: 'PowerChute USB HID features require ups_driver = "usb" (current driver: "mock")'
      }), {
        status: 404,
        headers: { 'Content-Type': 'application/json' }
      })
    ))

    const { store } = createStore()
    store.settings.value = [
      setting({ name: 'APC_TEST_SCHEDULE', domain: 'diagnostic', access: 'read-write', available: true })
    ]
    expect(store.highlightedSettings.value.map(item => item.name)).toContain('APC_TEST_SCHEDULE')

    await store.refreshSettings({ force: true })
    expect(store.settings.value).toEqual([])
    expect(store.settingsError.value).toBe('')
    expect(store.powerChuteUnavailableReason.value).toContain('ups_driver = "usb"')
  })

  it('tracks per-setting pending action keys independently during writes', async () => {
    let resolveWrite: ((response: Response) => void) | undefined
    vi.stubGlobal('fetch', vi.fn().mockImplementation((input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input)
      if (init?.method === 'PUT' && url.includes('/api/v1/config/general-settings/')) {
        return new Promise<Response>((resolve) => {
          resolveWrite = resolve
        })
      }
      if (url === '/api/v1/config') {
        return Promise.resolve(new Response(JSON.stringify({}), {
          status: 200,
          headers: { 'Content-Type': 'application/json' }
        }))
      }
      return Promise.resolve(new Response(JSON.stringify({ settings: [generalSetting('20')] }), {
        status: 200,
        headers: { 'Content-Type': 'application/json' }
      }))
    }))

    const { store, pendingKeys } = createStore()
    const initial = generalSetting('15')
    store.replaceGeneralConfigSettings([initial])

    const pending = store.writeGeneralConfigSetting(initial)
    expect(pendingKeys.value['general:ups.low_battery_percent']).toBe(true)
    expect(pendingKeys.value['setting:BATTERY_CAPACITY']).toBeFalsy()

    resolveWrite?.(new Response(JSON.stringify({
      name: 'ups.low_battery_percent',
      input: '20',
      value: '20',
      decoded: '20%',
      persisted: true
    }), {
      status: 200,
      headers: { 'Content-Type': 'application/json' }
    }))
    await pending

    expect(pendingKeys.value['general:ups.low_battery_percent']).toBeFalsy()
  })
})

function createStore() {
  const config = ref<ConfigResponse | null>(null)
  const snapshot = computed<UpsSnapshot | null>(() => null)
  const pendingKeys = ref<Record<string, boolean>>({})
  const store = useOpenApcSettings({
    client: computed(() => new OpenApcApi('test')),
    canWrite: computed(() => false),
    canPowerOff: computed(() => false),
    withPendingAction: async <T>(key: string, fn: () => Promise<T>): Promise<T> => {
      pendingKeys.value[key] = true
      try {
        return await fn()
      } finally {
        delete pendingKeys.value[key]
      }
    },
    error: ref(''),
    actionResult: ref(''),
    config,
    snapshot,
    isLowBattery: computed(() => false),
    isLowRuntime: computed(() => false),
    isHighOutputLoad: computed(() => false)
  })
  return { store, pendingKeys }
}

function setting(overrides: Partial<SettingResponse>): SettingResponse {
  return {
    name: 'SETTING',
    target: '0x0000:0x0000',
    domain: 'other',
    access: 'read',
    risk: 'read',
    openapc: 'SETTING',
    value_kind: 'integer',
    unit: null,
    allowed_values: null,
    minimum: null,
    maximum: null,
    step: null,
    general_write: false,
    available: true,
    value: null,
    decoded: null,
    error: null,
    ...overrides
  }
}

function generalSetting(value: string): GeneralConfigSettingResponse {
  return {
    name: 'ups.low_battery_percent',
    section: 'ups',
    key: 'low_battery_percent',
    label: 'Low battery threshold',
    description: 'Battery threshold.',
    value_kind: 'integer',
    unit: '%',
    minimum: 0,
    maximum: 100,
    step: 1,
    value,
    decoded: `${value}%`,
    writable: true
  }
}
