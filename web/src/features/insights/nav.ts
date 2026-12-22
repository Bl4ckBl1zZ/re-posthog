import { ChartLine } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  items: [{ label: 'Insights', to: '/project/$teamId/insights', icon: ChartLine, keywords: 'trends funnels retention paths graph' }],
}
