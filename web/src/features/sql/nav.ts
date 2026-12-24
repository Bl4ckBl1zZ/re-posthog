import { SquareTerminal } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Analyse',
  order: 30,
  items: [{ label: 'SQL', to: '/project/$teamId/sql', icon: SquareTerminal, keywords: 'hogql query editor' }],
}
