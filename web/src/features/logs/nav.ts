import { ScrollText, Waypoints } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Observe',
  order: 40,
  items: [
    { label: 'Logs', to: '/project/$teamId/logs', icon: ScrollText, keywords: 'opentelemetry otel console search tail' },
    { label: 'Traces', to: '/project/$teamId/traces', icon: Waypoints, keywords: 'opentelemetry otel spans tracing latency' },
  ],
  commands: [
    { label: 'Settings for logs and traces', to: '/project/$teamId/logs/settings', icon: ScrollText, keywords: 'retention limit' },
  ],
}
