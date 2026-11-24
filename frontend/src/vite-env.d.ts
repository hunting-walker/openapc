/// <reference types="vite/client" />

declare module '#build/app.config' {
  const appConfig: {
    ui: {
      colors: {
        primary: string
        neutral: string
      }
    }
  }
  export default appConfig
}

declare module 'virtual:openapc-icons' {
  import type { addCollection } from '@iconify/vue'
  export const lucideCollection: Parameters<typeof addCollection>[0]
}
