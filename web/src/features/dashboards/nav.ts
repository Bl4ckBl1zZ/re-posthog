import { LayoutDashboard } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Analyse',
  order: 10,
  items: [{ label: 'Dashboards', to: '/project/$teamId/dashboard', icon: LayoutDashboard, keywords: 'charts tiles' }],
}
