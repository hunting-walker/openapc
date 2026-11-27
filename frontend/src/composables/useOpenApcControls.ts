import { ref } from 'vue'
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

export function useOpenApcControls(context: OpenApcControlsContext) {
  const shutdownSeconds = ref(120)
  const confirmPowerOff = ref(false)

  async function runTestCommand(
    kind: 'self-test' | 'runtime-calibration' | 'abort-runtime-calibration'
  ) {
    if (!context.canWrite.value) {
      return
    }
    await context.withPendingAction(`control:${kind}`, async () => {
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
  }

  async function scheduleOutputShutdown() {
    if (!context.canPowerOff.value || !confirmPowerOff.value) {
      return
    }
    await context.withPendingAction('control:output-shutdown', async () => {
      const requestClient = context.client.value
      context.actionResult.value = ''
      context.error.value = ''
      try {
        const response = await requestClient.post<OutputShutdownResponse>(
          '/api/v1/ups/output-shutdowns',
          { seconds: Number(shutdownSeconds.value) }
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
  }

  async function resetEnergyCounter() {
    if (!context.canWrite.value) {
      return
    }
    await context.withPendingAction('control:energy-reset', async () => {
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
  }

  return {
    shutdownSeconds,
    confirmPowerOff,
    runTestCommand,
    scheduleOutputShutdown,
    resetEnergyCounter
  }
}
