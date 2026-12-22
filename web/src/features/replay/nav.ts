import { CirclePlay } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  items: [{ label: 'Session replay', to: '/project/$teamId/replay', icon: CirclePlay, keywords: 'recordings video' }],
}
