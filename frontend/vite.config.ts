import fs from 'node:fs'
import { createRequire } from 'node:module'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import zlib from 'node:zlib'
import { defineConfig, type Plugin } from 'vite'
import vue from '@vitejs/plugin-vue'
import vueRouter from 'vue-router/vite'
import vueLayouts from 'vite-plugin-vue-layouts'
import ui from '@nuxt/ui/vite'

const NUXT_UI_DEFAULT_LUCIDE_ICONS = [
  'arrow-down',
  'arrow-left',
  'arrow-right',
  'arrow-up',
  'arrow-up-right',
  'check',
  'chevron-down',
  'chevron-left',
  'chevron-right',
  'chevron-up',
  'chevrons-left',
  'chevrons-right',
  'circle-alert',
  'circle-check',
  'circle-x',
  'copy',
  'copy-check',
  'ellipsis',
  'eye',
  'eye-off',
  'file',
  'folder',
  'folder-open',
  'grip-vertical',
  'hash',
  'info',
  'lightbulb',
  'loader-circle',
  'menu',
  'minus',
  'monitor',
  'moon',
  'panel-left-close',
  'panel-left-open',
  'plus',
  'rotate-ccw',
  'search',
  'square',
  'sun',
  'terminal',
  'triangle-alert',
  'upload',
  'x'
]

function collectLucideIconNames(dir: string, out: Set<string>) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const fullPath = path.join(dir, entry.name)
    if (entry.isDirectory()) {
      collectLucideIconNames(fullPath, out)
      continue
    }
    if (!/\.(?:vue|ts|tsx|js|jsx)$/.test(entry.name)) {
      continue
    }
    const source = fs.readFileSync(fullPath, 'utf8')
    for (const match of source.matchAll(/i-lucide-([a-z0-9-]+)/g)) {
      if (match[1]) {
        out.add(match[1])
      }
    }
  }
}

function openapcOfflineIcons(): Plugin {
  const virtualId = 'virtual:openapc-icons'
  const resolvedVirtualId = `\0${virtualId}`
  const require = createRequire(import.meta.url)
  const srcDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), 'src')
  let isBuild = false
  let lastSignature = ''

  function readUsedIconNames(): string[] {
    const names = new Set<string>(NUXT_UI_DEFAULT_LUCIDE_ICONS)
    collectLucideIconNames(srcDir, names)
    return Array.from(names).sort()
  }

  return {
    name: 'openapc-offline-icons',
    configResolved(config) {
      isBuild = config.command === 'build'
    },
    resolveId(id) {
      if (id === virtualId) {
        return resolvedVirtualId
      }
    },
    load(id) {
      if (id !== resolvedVirtualId) {
        return
      }
      const sortedNames = readUsedIconNames()
      lastSignature = sortedNames.join(',')

      const raw = JSON.parse(
        fs.readFileSync(require.resolve('@iconify-json/lucide/icons.json'), 'utf8')
      ) as {
        prefix: string
        width?: number
        height?: number
        icons: Record<string, unknown>
        aliases?: Record<string, { parent: string }>
      }

      const icons: Record<string, unknown> = {}
      const aliases: Record<string, { parent: string }> = {}
      const missing: string[] = []
      for (const name of sortedNames) {
        if (raw.icons[name]) {
          icons[name] = raw.icons[name]
        } else if (raw.aliases?.[name]) {
          const alias = raw.aliases[name]
          aliases[name] = alias
          if (raw.icons[alias.parent]) {
            icons[alias.parent] = raw.icons[alias.parent]
          }
        } else {
          missing.push(name)
        }
      }

      if (missing.length > 0) {
        const message = `Unknown Lucide icon(s) in frontend/src: ${missing.join(', ')}`
        if (isBuild) {
          this.error(message)
        } else {
          this.warn(message)
        }
      }

      const collection = {
        prefix: raw.prefix,
        width: raw.width ?? 24,
        height: raw.height ?? 24,
        icons,
        aliases
      }
      return `export const lucideCollection = ${JSON.stringify(collection)}\n`
    },
    handleHotUpdate({ file, server }) {
      const resolved = path.resolve(file)
      if (!resolved.startsWith(srcDir) || !/\.(?:vue|ts|tsx|js|jsx)$/.test(resolved)) {
        return
      }
      const nextSignature = readUsedIconNames().join(',')
      if (nextSignature === lastSignature) {
        return
      }
      const mod = server.moduleGraph.getModuleById(resolvedVirtualId)
      if (mod) {
        server.moduleGraph.invalidateModule(mod)
        server.ws.send({ type: 'full-reload' })
      }
    }
  }
}

function openapcPrecompressAssets(): Plugin {
  let rootDir = path.dirname(fileURLToPath(import.meta.url))
  let outDir = 'dist'
  const compressibleExt = /\.(?:html|js|mjs|css|svg|json|txt|xml|wasm)$/i

  function compressTree(dir: string) {
    if (!fs.existsSync(dir)) {
      return
    }
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const fullPath = path.join(dir, entry.name)
      if (entry.isDirectory()) {
        compressTree(fullPath)
        continue
      }
      if (!entry.isFile() || !compressibleExt.test(entry.name)) {
        continue
      }
      const raw = fs.readFileSync(fullPath)
      if (raw.length < 512) {
        continue
      }
      const gz = zlib.gzipSync(raw, { level: 9 })
      if (gz.length * 10 < raw.length * 9) {
        fs.writeFileSync(`${fullPath}.gz`, gz)
      }
      const br = zlib.brotliCompressSync(raw, {
        params: {
          [zlib.constants.BROTLI_PARAM_QUALITY]: 11
        }
      })
      if (br.length < raw.length && br.length < gz.length) {
        fs.writeFileSync(`${fullPath}.br`, br)
      }
    }
  }

  return {
    name: 'openapc-precompress-assets',
    apply: 'build',
    configResolved(config) {
      rootDir = config.root
      outDir = config.build.outDir
    },
    closeBundle() {
      compressTree(path.resolve(rootDir, outDir))
    }
  }
}

// https://vitejs.dev/config/
export default defineConfig({
  plugins: [
    openapcOfflineIcons(),
    openapcPrecompressAssets(),
    vueRouter({
      dts: 'src/route-map.d.ts'
    }),
    vueLayouts(),
    vue(),
    ui({
      ui: {
        colors: {
          primary: 'green',
          neutral: 'zinc'
        }
      }
    })
  ],
  build: {
    rollupOptions: {
      output: {
        experimentalMinChunkSize: 10_000,
        manualChunks(rawId) {
          const id = rawId.replace(/\\/g, '/')
          if (
            id.includes('/node_modules/@unovis/')
            || id.includes('/node_modules/d3-')
            || id.includes('/node_modules/@emotion/')
          ) {
            return 'vendor-charts'
          }
          if (id.includes('/node_modules/@tanstack/')) {
            return 'vendor-table'
          }
          if (
            id.includes('/node_modules/vue/')
            || id.includes('/node_modules/@vue/')
            || id.includes('/node_modules/vue-router/')
            || id.includes('/node_modules/@vueuse/')
            || id.includes('/node_modules/@unhead/')
          ) {
            return 'vendor-vue'
          }
          if (
            id.includes('/node_modules/@nuxt/ui/')
            || id.includes('/node_modules/reka-ui/')
            || id.includes('/node_modules/@floating-ui/')
            || id.includes('/node_modules/tailwind-variants/')
            || id.includes('/node_modules/tailwind-merge/')
            || id.includes('/node_modules/@iconify/')
          ) {
            return 'vendor-ui'
          }
        }
      }
    }
  },
  server: {
    proxy: {
      '/api': 'http://127.0.0.1:6547'
    }
  }
})
