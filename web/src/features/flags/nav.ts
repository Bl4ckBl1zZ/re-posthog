import { Flag } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Release',
  order: 10,
  items: [{ label: 'Feature flags', to: '/project/$teamId/feature_flags', icon: Flag, keywords: 'toggle rollout' }],
}
