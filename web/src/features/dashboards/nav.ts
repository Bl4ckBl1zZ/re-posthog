import { House, LayoutDashboard } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Analyse',
  order: 10,
  items: [
    { label: 'Home', to: '/project/$teamId/home', icon: House, keywords: 'start overview recent' },
    { label: 'Dashboards', to: '/project/$teamId/dashboard', icon: LayoutDashboard, keywords: 'charts tiles templates' },
  ],
}
