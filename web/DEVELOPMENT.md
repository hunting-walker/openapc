# OpenAPC Web UI - Developer Guide

## Project Structure

```
web/
├── public/               # Static assets
│   └── openapc-logo.svg # Application logo
├── src/
│   ├── assets/
│   │   └── css/
│   │       └── main.css # Global styles and component CSS
│   ├── App.vue          # Root component (956 lines)
│   ├── api.ts           # API client (65 lines)
│   ├── types.ts         # TypeScript type definitions (109 lines)
│   ├── main.ts          # Application entry point
│   └── vite-env.d.ts    # Vite type declarations
├── index.html           # HTML entry point
├── vite.config.ts       # Vite configuration
├── tsconfig*.json       # TypeScript configuration
├── package.json         # Dependencies and scripts
├── deploy.sh            # Deployment script
└── *.md                 # Documentation

Total: ~1,315 lines of source code
Build output: 648 KB (dist/)
Dependencies: 188 MB (node_modules/)
```

## Architecture

### Single-File Component Design

The entire UI is implemented as a single Vue component (`App.vue`) for simplicity and cohesion. This approach:

- **Reduces complexity**: No prop drilling or state sharing across components
- **Improves performance**: Fewer component boundaries, less overhead
- **Simplifies reasoning**: All state and logic in one place
- **Enables better code splitting**: Vite handles the rest

For larger applications, this would be split into:
- `views/Dashboard.vue`
- `views/Settings.vue`
- `views/Controls.vue`
- `components/Sidebar.vue`
- `components/MetricCard.vue`
- etc.

### State Management

Uses Vue 3 Composition API with reactive refs:

```typescript
// Authentication state
const token = ref(sessionStorage.getItem('openapc.token') ?? '')
const apiBase = ref(sessionStorage.getItem('openapc.apiBase') ?? '')

// Data state
const health = ref<HealthResponse | null>(null)
const snapshot = ref<SnapshotResponse | null>(null)
const config = ref<ConfigResponse | null>(null)
const settings = ref<SettingResponse[]>([])

// UI state
const activeView = ref<View>('dashboard')
const loading = ref(false)
const error = ref('')
```

### Computed Properties

Derived state is computed for reactivity:

```typescript
const connected = computed(() => token.value.trim().length > 0)
const canWrite = computed(() => config.value?.web.allow_writes ?? false)
const canPowerOff = computed(() => config.value?.web.allow_power_off ?? false)
const filteredSettings = computed(() => /* filter logic */)
```

### Data Flow

```
User Action
    ↓
Event Handler (async function)
    ↓
API Client (OpenApcApi)
    ↓
REST API (OpenAPC agent)
    ↓
Response
    ↓
Update Reactive Refs
    ↓
Vue Reactivity System
    ↓
Template Re-render
```

### Auto-Refresh Loop

```typescript
let refreshTimer: ReturnType<typeof window.setInterval> | null = null

function startAutoRefresh() {
  stopAutoRefresh()
  if (!connected.value || !autoRefresh.value) return
  
  refreshTimer = window.setInterval(() => {
    if (!loading.value) {
      void refreshAll()
    }
  }, refreshIntervalMs.value)
}
```

- Starts on mount if connected
- Respects agent poll interval from config
- Suspends during active operations
- Stops on disconnect or manual disable

## API Client Design

Type-safe wrapper around `fetch`:

```typescript
export class OpenApcApi {
  constructor(
    private readonly token: string,
    private readonly baseUrl = ''
  ) {}

  async get<T>(path: string): Promise<T>
  async post<T>(path: string, body?: unknown): Promise<T>
  async put<T>(path: string, body: unknown): Promise<T>
  async delete<T>(path: string): Promise<T>
}
```

Features:
- Automatic bearer token injection
- JSON request/response handling
- Error extraction from response
- TypeScript generics for type safety
- Custom error class with status code

## Type System

All API responses are strongly typed:

```typescript
export interface SnapshotResponse {
  driver: string
  timestamp_secs: number
  snapshot: UpsSnapshot
}

export interface UpsSnapshot {
  line_state: LineState
  battery_capacity_percent: number | null
  runtime_remaining_secs: number | null
  load_percent: number | null
  model: string | null
  serial: string | null
  raw_status: string | null
}
```

Benefits:
- IDE autocomplete
- Compile-time type checking
- Runtime confidence
- Self-documenting code

## View System

Three views controlled by `activeView` ref:

```typescript
type View = 'dashboard' | 'settings' | 'controls'
const activeView = ref<View>('dashboard')
```

Template uses `v-if` to conditionally render:

```vue
<section v-if="activeView === 'dashboard'">...</section>
<section v-else-if="activeView === 'settings'">...</section>
<section v-else>...</section>
```

Navigation:

```typescript
const navItems = computed(() => [
  { id: 'dashboard', label: 'Dashboard', icon: 'i-lucide-layout-dashboard' },
  { id: 'settings', label: 'Settings', icon: 'i-lucide-sliders-horizontal' },
  { id: 'controls', label: 'Controls', icon: 'i-lucide-power' }
])
```

## Styling Strategy

### Nuxt UI Components

Pre-built components from Nuxt UI:

- `UCard` - Card container
- `UButton` - Button with loading/disabled states
- `UInput` - Text input
- `UBadge` - Status badge
- `UAlert` - Alert messages
- `UCheckbox` - Checkbox
- `UFormField` - Form field wrapper
- `UDashboardSidebar` - Collapsible sidebar
- `UDashboardPanel` - Main content panel
- `UDashboardNavbar` - Top navigation bar
- `UDashboardToolbar` - Secondary toolbar

### Custom CSS

Component-specific styles in `main.css`:

- `.metric-grid` - Responsive metrics grid
- `.dashboard-shell` - Two-column layout
- `.dashboard-status` - Status card
- `.settings-table` - Settings table
- `.policy-tile` - Protection policy cards
- `.capability-stat` - Capability statistics
- etc.

### Responsive Design

Mobile-first approach with breakpoints:

```css
@media (max-width: 1024px) {
  .dashboard-shell {
    grid-template-columns: 1fr;
  }
}

@media (max-width: 640px) {
  .dashboard-dl {
    grid-template-columns: 1fr;
  }
}
```

## Error Handling

### API Errors

```typescript
try {
  const response = await client.value.get<SnapshotResponse>('/api/v1/ups/snapshot')
  snapshot.value = response
  error.value = ''
} catch (err) {
  error.value = errorMessage(err)
  if (err instanceof ApiError && err.status === 401) {
    sessionStorage.removeItem('openapc.token')
  }
}
```

### User Feedback

- Global error banner at top of content
- Per-section error messages (dashboard, settings, target)
- Success notifications for actions
- Loading states for async operations

## Performance Optimizations

### Computed Properties

Memoized calculations that only re-run when dependencies change:

```typescript
const filteredSettings = computed(() => {
  const query = settingsQuery.value.trim().toLowerCase()
  return settings.value.filter(/* expensive filtering */)
})
```

### Batched API Calls

All dashboard data loaded in parallel:

```typescript
const [nextHealth, nextSnapshot, nextConfig] = await Promise.all([
  client.value.get<HealthResponse>('/api/v1/health'),
  client.value.get<SnapshotResponse>('/api/v1/ups/snapshot'),
  client.value.get<ConfigResponse>('/api/v1/config')
])
```

### Conditional Rendering

Only render active view:

```vue
<section v-if="activeView === 'dashboard'">
  <!-- Only rendered when active -->
</section>
```

### Tree-Shaking

Vite automatically removes unused code from production builds.

## Build Configuration

### Vite Config

```typescript
export default defineConfig({
  plugins: [
    vue(),
    ui({
      ui: {
        colors: {
          primary: 'emerald',
          neutral: 'stone'
        }
      }
    })
  ],
  server: {
    proxy: {
      '/api': 'http://127.0.0.1:6547'  // Proxy API requests in dev
    }
  }
})
```

### TypeScript Config

Strict mode enabled:

```json
{
  "compilerOptions": {
    "strict": true,
    "noUnusedLocals": true,
    "noUnusedParameters": true,
    "noFallthroughCasesInSwitch": true,
    "noUncheckedSideEffectImports": true
  }
}
```

## Testing Strategy

Currently no automated tests. Recommended additions:

### Unit Tests (Vitest)

```typescript
import { describe, it, expect } from 'vitest'
import { formatDuration, formatPercent } from './utils'

describe('formatDuration', () => {
  it('formats seconds', () => {
    expect(formatDuration(45)).toBe('0m 45s')
  })
  
  it('formats minutes', () => {
    expect(formatDuration(300)).toBe('5m 0s')
  })
  
  it('formats hours', () => {
    expect(formatDuration(7200)).toBe('2h 0m')
  })
})
```

### Component Tests (Vue Test Utils)

```typescript
import { mount } from '@vue/test-utils'
import App from './App.vue'

describe('App', () => {
  it('shows login when not connected', () => {
    const wrapper = mount(App)
    expect(wrapper.find('form').exists()).toBe(true)
  })
})
```

### E2E Tests (Playwright)

```typescript
import { test, expect } from '@playwright/test'

test('dashboard displays UPS status', async ({ page }) => {
  await page.goto('/')
  await page.fill('input[type="password"]', 'test-token')
  await page.click('button[type="submit"]')
  await expect(page.locator('h1')).toContainText('Online')
})
```

## Development Workflow

### Local Development

```bash
npm run dev      # Start dev server with HMR
npm run build    # Production build
npm run preview  # Preview production build
npm run typecheck # Type checking without build
```

### Hot Module Replacement (HMR)

Vite automatically reloads changed files without full page refresh.

### Browser DevTools

Vue DevTools extension recommended:
- Inspect component tree
- View reactive state
- Track performance
- Debug events

## Debugging Tips

### API Calls

Use browser Network tab to inspect:
- Request headers (Bearer token)
- Response status and body
- Timing and size

### State

Add watchers for debugging:

```typescript
watch(snapshot, (newVal) => {
  console.log('Snapshot updated:', newVal)
})
```

### Breakpoints

Set breakpoints in event handlers:

```typescript
async function connect() {
  debugger  // Execution pauses here
  const nextToken = tokenDraft.value.trim()
  // ...
}
```

### Vue DevTools

- Inspect component data
- View computed properties
- Track events and watchers
- Analyze performance

## Security Considerations

### Token Storage

- Stored in `sessionStorage` (cleared on tab close)
- Not in `localStorage` (persists across sessions)
- Never in URL or cookies
- Not logged to console

### API Permissions

UI respects backend permissions:
- `allow_writes` gates setting writes and test commands
- `allow_power_off` gates output shutdown
- Buttons disabled when permission missing

### Input Validation

- Token required (non-empty)
- Numeric inputs validated by HTML5
- Setting values validated by backend

### HTTPS

Always use HTTPS in production:
- Protects token in transit
- Prevents MITM attacks
- Required for secure contexts

## Deployment Checklist

- [ ] Build with `npm run build`
- [ ] Verify `dist/` contents
- [ ] Configure web server reverse proxy
- [ ] Set up HTTPS certificate
- [ ] Test API connectivity
- [ ] Verify authentication works
- [ ] Check permissions (writes, power-off)
- [ ] Test on target browsers
- [ ] Monitor error logs

## Contributing

When adding features:

1. **Update types** in `types.ts` for new API responses
2. **Add API methods** in `api.ts` if needed
3. **Update component** in `App.vue`
4. **Test locally** with `npm run dev`
5. **Run type check** with `npm run typecheck`
6. **Build** with `npm run build`
7. **Update docs** (README, FEATURES, etc.)

## Common Patterns

### Adding a New View

1. Add to view type: `type View = 'dashboard' | 'settings' | 'controls' | 'newview'`
2. Add nav item to `navItems` computed
3. Add section to template: `<section v-else-if="activeView === 'newview'">`
4. Implement view logic

### Adding an API Endpoint

1. Add response type to `types.ts`
2. Add method to `OpenApcApi` class (if needed)
3. Create async function to call API
4. Store result in reactive ref
5. Display in template

### Adding a Setting

1. Fetch from `/api/v1/powerchute/settings`
2. Filter in `filteredSettings` computed
3. Display in settings table
4. Handle write in `writeSelectedSetting`

## Resources

- [Vue 3 Documentation](https://vuejs.org/)
- [Nuxt UI Documentation](https://ui.nuxt.com/)
- [Vite Documentation](https://vitejs.dev/)
- [TypeScript Documentation](https://www.typescriptlang.org/)
- [Tailwind CSS Documentation](https://tailwindcss.com/)

## License

Same as OpenAPC (see root LICENSE file).
