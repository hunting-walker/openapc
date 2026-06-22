# OpenAPC Web UI - Feature List

## Overview

Modern single-page application (SPA) for monitoring and controlling APC UPS devices through the OpenAPC REST API.

## Core Features

### Authentication
- [x] Bearer token authentication
- [x] Session storage for token persistence
- [x] Configurable API base URL
- [x] Auto-disconnect on 401 errors

### Dashboard View

#### Status Display
- [x] Real-time UPS status card with contextual messaging
- [x] Health indicator with color-coded badges
- [x] Line state (online/on_battery) with visual alerts
- [x] Low battery and low runtime warnings
- [x] Last refresh timestamp

#### Metrics
- [x] Line state with status icon
- [x] Battery capacity percentage
- [x] Runtime remaining (formatted as hours/minutes)
- [x] Load percentage
- [x] Driver information

#### Protection Policy
- [x] Low battery threshold display
- [x] Low runtime threshold display
- [x] Host shutdown configuration (armed/dry-run)
- [x] UPS output shutdown configuration
- [x] Current vs. configured values comparison

#### PowerChute Capability
- [x] Statistics summary (total, available, writable, power control)
- [x] Quick preview of key settings
- [x] Click-through to full settings view
- [x] Real-time value display

#### Quick Actions
- [x] Self-test button (respects `allow_writes`)
- [x] Runtime calibration button (respects `allow_writes`)
- [x] Output shutdown shortcut (respects `allow_power_off`)
- [x] Action result notifications

#### UPS Identity
- [x] Model name
- [x] Serial number
- [x] Raw status string
- [x] USB device path
- [x] Serial port (if applicable)
- [x] Driver type

#### API Policy
- [x] Bind address display
- [x] Token configuration status
- [x] Write permission status
- [x] Power-off permission status

### Events View

#### Event Monitoring
- [x] Recent agent event timeline
- [x] Severity summary cards
- [x] Filtering by time window, severity, event type, and message text
- [x] Global refresh and filter-driven event reloads
- [x] Color-coded event rows and icons

### Settings View

#### Semantic Browser
- [x] PowerChute capability summary for availability, writes, commands, and power-impacting settings
- [x] Domain navigation for power control, diagnostics, input, output, battery, state, alarm, identity, and other settings
- [x] Operational control cards for key UPS telemetry, transfer policy, tests, alarms, and shutdown timing
- [x] Search by friendly label, raw name, target, domain, OpenAPC coverage, or decoded value
- [x] Filter by availability, writability, command fields, or unavailable settings
- [x] Secondary Settings tabs for General, Controls, and Browser
- [x] Sortable browser list by setting, domain, access, or current value
- [x] Color-coded access and risk badges

#### Setting Details
- [x] Inline setting rows with friendly label, raw PowerChute name, domain, and OpenAPC coverage
- [x] Target HID path display in raw metadata
- [x] Risk level display
- [x] Value kind (integer, enum, etc.)
- [x] Allowed values or unit
- [x] Current value (raw and decoded)
- [x] Availability status

#### Setting Editor
- [x] Direct inline value editor with enum option picker where metadata is available
- [x] Per-setting write button (respects `allow_writes`)
- [x] Success/error feedback
- [x] Auto-refresh after write
- [x] Input validation

### Controls View

#### Self-Test
- [x] Start self-test button
- [x] Respects `allow_writes` permission
- [x] Result notification

#### Runtime Calibration
- [x] Start calibration button
- [x] Abort calibration button
- [x] Respects `allow_writes` permission
- [x] Result notification

#### Output Shutdown
- [x] Delay configuration (seconds)
- [x] Confirmation checkbox
- [x] Schedule button (respects `allow_power_off`)
- [x] Result notification
- [x] Warning color scheme

#### Shutdown Target
- [x] Display PowerChute shutdown target HID path
- [x] Current target value
- [x] Error handling

### Navigation

#### Sidebar
- [x] Collapsible/expandable
- [x] Resizable width
- [x] Logo and version display
- [x] View navigation (Dashboard, Settings, Controls)
- [x] Line state badge in footer
- [x] Disconnect button
- [x] Persistent state (localStorage)

#### Toolbar
- [x] Current view title
- [x] API version badge
- [x] Manual refresh button
- [x] Refresh button loading state
- [x] Live timestamp display
- [x] Last refresh time
- [x] Server address display
- [x] Auto-refresh toggle

### Data Management

#### Auto-Refresh
- [x] Configurable via checkbox
- [x] Respects agent poll interval from config
- [x] Minimum 5-second interval
- [x] Suspends during active operations
- [x] Persistent preference (sessionStorage)

#### Error Handling
- [x] API error display with contextual messages
- [x] Network error handling
- [x] 401 auto-disconnect
- [x] Per-section error display (dashboard, settings, target)
- [x] User-friendly error messages

#### Loading States
- [x] Global loading indicator
- [x] Per-button loading states
- [x] Disabled states during operations
- [x] Optimistic UI updates

### UI/UX

#### Responsive Design
- [x] Mobile-friendly layout
- [x] Collapsible sidebar on small screens
- [x] Adaptive grid layouts
- [x] Responsive tables with horizontal scroll

#### Accessibility
- [x] Semantic HTML structure
- [x] ARIA labels and roles
- [x] Keyboard navigation
- [x] Focus indicators
- [x] Color contrast compliance

#### Visual Design
- [x] Consistent color scheme
- [x] Icon-based navigation
- [x] Status-aware color coding (success/warning/error)
- [x] Smooth transitions
- [x] Card-based layout
- [x] Badge indicators

#### Theming
- [x] Nuxt UI design system
- [x] Tailwind CSS 4
- [x] Emerald/stone color palette
- [x] Custom CSS variables
- [x] Consistent spacing and typography

## API Integration

### Endpoints
- [x] GET `/api/v1/health` - Service health
- [x] GET `/api/v1/events` - Recent agent events with time, kind, and severity filters
- [x] GET `/api/v1/ups/snapshot` - UPS telemetry
- [x] GET `/api/v1/ups/history` - UPS telemetry history
- [x] GET `/api/v1/config` - Agent configuration
- [x] GET `/api/v1/powerchute/settings` - Settings list
- [x] GET `/api/v1/powerchute/settings/:name` - Individual setting
- [x] PUT `/api/v1/powerchute/settings/:name` - Write setting
- [x] GET `/api/v1/ups/shutdown-target` - Shutdown target
- [x] POST `/api/v1/ups/self-tests` - Start self-test
- [x] POST `/api/v1/ups/runtime-calibrations` - Start calibration
- [x] DELETE `/api/v1/ups/runtime-calibrations/current` - Abort calibration
- [x] POST `/api/v1/ups/output-shutdowns` - Schedule output shutdown

### Client Features
- [x] Type-safe API client class
- [x] Automatic bearer token injection
- [x] JSON request/response handling
- [x] Error message extraction
- [x] TypeScript type definitions for all responses

## Technical Stack

- **Framework**: Vue 3.5 (Composition API, `<script setup>`)
- **UI Library**: Nuxt UI 4.8 (Tailwind CSS 4)
- **Build Tool**: Vite 7.3
- **Language**: TypeScript 6.0
- **Routing**: Vue Router 5.1 (dependency, not actively used)
- **State Management**: Vue Composition API (reactive refs)
- **Storage**: sessionStorage for preferences

## Code Quality

- [x] TypeScript strict mode
- [x] Type-safe API responses
- [x] Computed properties for derived state
- [x] Watchers for side effects
- [x] Lifecycle hooks for cleanup
- [x] No prop drilling (composition API)
- [x] Single-file components
- [x] Modular CSS with scoped styles

## Build & Deployment

- [x] Production build with tree-shaking
- [x] Asset optimization (minification, gzip)
- [x] Static SPA output
- [x] Deployment script
- [x] Web server configuration examples (nginx, Caddy)
- [x] Reverse proxy setup for API

## Documentation

- [x] README with overview and API docs
- [x] QUICKSTART guide
- [x] Deployment examples
- [x] Feature list (this document)
- [x] Type definitions

## Browser Support

Modern browsers with ES2020 support:
- Chrome/Edge 90+
- Firefox 88+
- Safari 14+

## Performance

- **Bundle Size**:
  - HTML: 0.44 kB
  - CSS: 198 kB (29 kB gzipped)
  - JavaScript: 445 kB (134 kB gzipped)

- **Load Time**: Fast initial load, instant navigation
- **Auto-refresh**: Configurable, respects agent poll interval
- **API Calls**: Batched on refresh, individual on user actions

## Security

- [x] Bearer token authentication required
- [x] Token stored in sessionStorage (cleared on tab close)
- [x] No token in URL or localStorage
- [x] Permission-based feature gating (`allow_writes`, `allow_power_off`)
- [x] Confirmation required for dangerous operations
- [x] HTTPS recommended for production

## Known Limitations

- No multi-UPS support (agent limitation)
- No historical data or charts (agent doesn't store history)
- No real-time WebSocket updates (uses polling)
- No offline mode
- No mobile app (web-only)

## Future Enhancements

Potential future improvements (not currently implemented):
- Historical data charts
- Email/webhook notifications
- Multi-UPS dashboard
- Dark/light theme toggle
- Custom alert thresholds
- Export data to CSV/JSON
- WebSocket real-time updates
- Mobile app wrapper
