import { Bell } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Analyse',
  order: 60,
  items: [
    { label: 'Alerts', to: '/project/$teamId/alerts', icon: Bell, keywords: 'subscriptions reports e-mail slack threshold anomaly' },
  ],
}
