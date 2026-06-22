import { reactive } from 'vue'
import appConfig from '#build/app.config'

const themeConfig = reactive(appConfig)

export function useAppTheme() {
  return themeConfig
}
