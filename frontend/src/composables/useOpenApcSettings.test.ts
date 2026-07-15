import { computed, ref } from 'vue'
import { describe, expect, it } from 'vitest'

import { OpenApcApi } from '../api'
import type {
  ConfigResponse,
  GeneralConfigSettingResponse,
  SettingResponse,
  UpsSnapshot
} from '../types/openapc'
import { useOpenApcSettings } from './useOpenApcSettings'

describe('useOpenApcSettings', () => {
  it('keeps setting statistics, domain filters, and labels together', () => {
    const store = createStore()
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
    const store = createStore()
    const initial = generalSetting('15')
    store.replaceGeneralConfigSettings([initial])
    expect(store.generalConfigDrafts.value[initial.name]).toBe('15')

    store.generalConfigDrafts.value[initial.name] = '20'
    store.replaceGeneralConfigSettings([generalSetting('25')])

    expect(store.generalConfigSettings.value[0]?.value).toBe('25')
    expect(store.generalConfigDrafts.value[initial.name]).toBe('20')
  })
})

function createStore() {
  const config = ref<ConfigResponse | null>(null)
  const snapshot = computed<UpsSnapshot | null>(() => null)
  return useOpenApcSettings({
    client: computed(() => new OpenApcApi('test')),
    canWrite: computed(() => false),
    canPowerOff: computed(() => false),
    loading: ref(false),
    error: ref(''),
    actionResult: ref(''),
    config,
    snapshot,
    isLowBattery: computed(() => false),
    isLowRuntime: computed(() => false),
    isHighOutputLoad: computed(() => false)
  })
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
