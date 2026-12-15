import { ref, watch } from 'vue'
import type { ComputedRef, Ref } from 'vue'

import type { OpenApcApi } from '../api'
import type {
  EnergyResetResponse,
  OutputShutdownResponse,
  TestCommandResponse
} from '../types/openapc'
import { errorMessage } from '../utils/openapc'

interface OpenApcControlsContext {
  client: ComputedRef<OpenApcApi>
  canWrite: ComputedRef<boolean>
  canPowerOff: ComputedRef<boolean>
  withPendingAction: <T>(key: string, fn: () => Promise<T>) => Promise<T>
  error: Ref<string>
  actionResult: Ref<string>
  refreshLiveData: (options?: { includeEvents?: boolean }) => Promise<void>
  refreshShutdownTarget: () => Promise<void>
}

export function parseShutdownSeconds(raw: number | string | undefined): number | null {
  if (raw == null) {
    return null
  }
  const normalized = String(raw).trim()
  if (!/^\d+$/.test(normalized)) {
    return null
  }
  const parsed = Number.parseInt(normalized, 10)
  if (!Number.isSafeInteger(parsed) || parsed < 0 || parsed > 2_147_483_647) {
    return null
  }
  return parsed
}

export function useOpenApcControls(context: OpenApcControlsContext) {
  const shutdownSeconds = ref<string | number | undefined>(120)
  const confirmPowerOff = ref(false)
  const inFlightControls = new Set<string>()

  watch(shutdownSeconds, () => {
    confirmPowerOff.value = false
  })

  async function runTestCommand(
    kind: 'self-test' | 'runtime-calibration' | 'abort-runtime-calibration'
  ) {
    const actionKey = `control:${kind}`
    if (!context.canWrite.value || inFlightControls.has(actionKey)) {
      return
    }
    inFlightControls.add(actionKey)
    try {
      await context.withPendingAction(actionKey, async () => {
        const requestClient = context.client.value
        context.actionResult.value = ''
        context.error.value = ''
        try {
          const response = kind === 'self-test'
            ? await requestClient.post<TestCommandResponse>('/api/v1/ups/self-tests')
            : kind === 'runtime-calibration'
              ? await requestClient.post<TestCommandResponse>('/api/v1/ups/runtime-calibrations')
              : await requestClient.delete<TestCommandResponse>('/api/v1/ups/runtime-calibrations/current')
          if (context.client.value !== requestClient) {
            return
          }
          context.actionResult.value = `${response.command}: ${response.status}`
          void context.refreshLiveData({ includeEvents: true })
        } catch (err) {
          if (context.client.value !== requestClient) {
            return
          }
          context.error.value = errorMessage(err)
        }
      })
    } finally {
      inFlightControls.delete(actionKey)
    }
  }

  async function scheduleOutputShutdown() {
    const actionKey = 'control:output-shutdown'
    if (!context.canPowerOff.value || !confirmPowerOff.value || inFlightControls.has(actionKey)) {
      return
    }
    const seconds = parseShutdownSeconds(shutdownSeconds.value)
    if (seconds == null) {
      context.error.value = 'Shutdown delay must be a non-negative integer (0 to 2147483647)'
      return
    }
    inFlightControls.add(actionKey)
    try {
      await context.withPendingAction(actionKey, async () => {
        const requestClient = context.client.value
        context.actionResult.value = ''
        context.error.value = ''
        try {
          const response = await requestClient.post<OutputShutdownResponse>(
            '/api/v1/ups/output-shutdowns',
            { seconds }
          )
          if (context.client.value !== requestClient) {
            return
          }
          context.actionResult.value = `UPS output shutdown scheduled at ${response.delay_secs}s`
          confirmPowerOff.value = false
          await context.refreshShutdownTarget()
        } catch (err) {
          if (context.client.value !== requestClient) {
            return
          }
          context.error.value = errorMessage(err)
        }
      })
    } finally {
      inFlightControls.delete(actionKey)
    }
  }

  async function resetEnergyCounter() {
    const actionKey = 'control:energy-reset'
    if (!context.canWrite.value || inFlightControls.has(actionKey)) {
      return
    }
    inFlightControls.add(actionKey)
    try {
      await context.withPendingAction(actionKey, async () => {
        const requestClient = context.client.value
        context.actionResult.value = ''
        context.error.value = ''
        try {
          await requestClient.post<EnergyResetResponse>('/api/v1/ups/energy-resets')
          if (context.client.value !== requestClient) {
            return
          }
          context.actionResult.value = 'Energy counter reset'
          await context.refreshLiveData({ includeEvents: false })
        } catch (err) {
          if (context.client.value !== requestClient) {
            return
          }
          context.error.value = errorMessage(err)
        }
      })
    } finally {
      inFlightControls.delete(actionKey)
    }
  }

  return {
    shutdownSeconds,
    confirmPowerOff,
    runTestCommand,
    scheduleOutputShutdown,
    resetEnergyCounter
  }
}
