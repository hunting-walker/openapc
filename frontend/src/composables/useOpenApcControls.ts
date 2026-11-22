import { ref } from 'vue'
import type { ComputedRef, Ref } from 'vue'

import type { OpenApcApi } from '../api'
import type {
  EnergyResetResponse,
  NotifyTestResponse,
  OutputShutdownResponse,
  TestCommandResponse
} from '../types/openapc'
import { errorMessage } from '../utils/openapc'

interface OpenApcControlsContext {
  client: ComputedRef<OpenApcApi>
  canWrite: ComputedRef<boolean>
  canPowerOff: ComputedRef<boolean>
  loading: Ref<boolean>
  error: Ref<string>
  actionResult: Ref<string>
  refreshAll: () => Promise<void>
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
    context.actionResult.value = ''
    context.error.value = ''
    context.loading.value = true
    try {
      const response = kind === 'self-test'
        ? await context.client.value.post<TestCommandResponse>('/api/v1/ups/self-tests')
        : kind === 'runtime-calibration'
          ? await context.client.value.post<TestCommandResponse>('/api/v1/ups/runtime-calibrations')
          : await context.client.value.delete<TestCommandResponse>('/api/v1/ups/runtime-calibrations/current')
      context.actionResult.value = `${response.command}: ${response.status}`
    } catch (err) {
      context.error.value = errorMessage(err)
    }
    context.loading.value = false
  }

  async function scheduleOutputShutdown() {
    if (!context.canPowerOff.value || !confirmPowerOff.value) {
      return
    }
    context.actionResult.value = ''
    context.error.value = ''
    context.loading.value = true
    try {
      const response = await context.client.value.post<OutputShutdownResponse>(
        '/api/v1/ups/output-shutdowns',
        { seconds: Number(shutdownSeconds.value) }
      )
      context.actionResult.value = `UPS output shutdown scheduled at ${response.delay_secs}s`
      confirmPowerOff.value = false
      await context.refreshShutdownTarget()
    } catch (err) {
      context.error.value = errorMessage(err)
    }
    context.loading.value = false
  }

  async function resetEnergyCounter() {
    if (!context.canWrite.value) {
      return
    }
    context.actionResult.value = ''
    context.error.value = ''
    context.loading.value = true
    try {
      await context.client.value.post<EnergyResetResponse>('/api/v1/ups/energy-resets')
      context.actionResult.value = 'Energy counter reset'
      await context.refreshAll()
    } catch (err) {
      context.error.value = errorMessage(err)
    }
    context.loading.value = false
  }

  async function sendTestNotification(channel?: string) {
    if (!context.canWrite.value) {
      return
    }
    context.actionResult.value = ''
    context.error.value = ''
    context.loading.value = true
    try {
      const response = await context.client.value.post<NotifyTestResponse>(
        '/api/v1/notify/test',
        channel ? { channel } : undefined
      )
      const failed = response.results.filter(result => !result.ok)
      if (failed.length === 0) {
        const names = response.results.map(result => `${result.name} (${result.duration_ms}ms)`).join(', ')
        context.actionResult.value = `Test notification sent: ${names}`
      } else {
        const details = failed
          .map(result => `${result.name}: ${result.error ?? 'delivery failed'}`)
          .join('; ')
        context.error.value = `Notification test failed: ${details}`
      }
    } catch (err) {
      context.error.value = errorMessage(err)
    }
    context.loading.value = false
  }

  return {
    shutdownSeconds,
    confirmPowerOff,
    runTestCommand,
    scheduleOutputShutdown,
    resetEnergyCounter,
    sendTestNotification
  }
}
