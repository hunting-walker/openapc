import fs from 'node:fs'
import { createRequire } from 'node:module'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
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

  return {
    name: 'openapc-offline-icons',
    resolveId(id) {
      if (id === virtualId) {
        return resolvedVirtualId
      }
    },
    load(id) {
      if (id !== resolvedVirtualId) {
        return
      }
      const names = new Set<string>(NUXT_UI_DEFAULT_LUCIDE_ICONS)
      collectLucideIconNames(srcDir, names)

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
      for (const name of Array.from(names).sort()) {
        if (raw.icons[name]) {
          icons[name] = raw.icons[name]
        } else if (raw.aliases?.[name]) {
          const alias = raw.aliases[name]
          aliases[name] = alias
          if (raw.icons[alias.parent]) {
            icons[alias.parent] = raw.icons[alias.parent]
          }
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
    }
  }
}

// https://vitejs.dev/config/
export default defineConfig({
  plugins: [
    openapcOfflineIcons(),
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
  server: {
    proxy: {
      '/api': 'http://127.0.0.1:6547'
    }
  }
})
