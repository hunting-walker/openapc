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
