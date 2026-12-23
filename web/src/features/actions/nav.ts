import { MousePointerClick, Plus } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Data',
  order: 35,
  items: [
    { label: 'Actions', to: '/project/$teamId/actions', icon: MousePointerClick, keywords: 'events clicks autocapture' },
  ],
  commands: [{ label: 'New action', to: '/project/$teamId/actions/new', icon: Plus }],
}
