import { ChartLine, Plus } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Analyse',
  order: 20,
  items: [{ label: 'Insights', to: '/project/$teamId/insights', icon: ChartLine, keywords: 'trends funnels retention paths graph' }],
  commands: [{ label: 'New insight', to: '/project/$teamId/insights/new', icon: Plus, keywords: 'create chart trends funnel retention paths stickiness lifecycle' }],
}
