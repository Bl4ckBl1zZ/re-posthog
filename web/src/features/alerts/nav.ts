import { Bell, Mail } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Analyse',
  order: 60,
  items: [
    { label: 'Alerts', to: '/project/$teamId/alerts', icon: Bell, keywords: 'threshold anomaly notify message' },
    { label: 'Subscriptions', to: '/project/$teamId/subscriptions', icon: Mail, keywords: 'reports e-mail slack teams schedule' },
  ],
}
