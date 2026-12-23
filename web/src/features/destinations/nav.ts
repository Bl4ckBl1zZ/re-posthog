import { Send } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Data',
  order: 60,
  items: [
    {
      label: 'Destinations',
      to: '/project/$teamId/destinations',
      icon: Send,
      covers: ['batch_exports/'],
      keywords: 'webhooks slack discord teams email batch export s3 parquet pipeline',
    },
  ],
  commands: [{ label: 'New destination', to: '/project/$teamId/destinations/new', icon: Send, keywords: 'webhook' }],
}
