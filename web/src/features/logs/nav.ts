import { ScrollText, Waypoints } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Observe',
  order: 40,
  items: [
    { label: 'Logs', to: '/project/$teamId/logs', icon: ScrollText, keywords: 'opentelemetry otel console search tail' },
    { label: 'Tracing', to: '/project/$teamId/traces', icon: Waypoints, keywords: 'opentelemetry otel spans traces latency operations' },
  ],
  commands: [
    { label: 'Alerts on logs', to: '/project/$teamId/logs/alerts', icon: ScrollText, keywords: 'notify threshold' },
    { label: 'SQL on logs', to: '/project/$teamId/logs/sql', icon: ScrollText, keywords: 'query' },
    { label: 'Settings for logs and traces', to: '/project/$teamId/logs/settings', icon: ScrollText, keywords: 'retention limit drop rules sampling configuration' },
  ],
}
