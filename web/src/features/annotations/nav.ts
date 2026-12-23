import { MessageSquareText } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Analyse',
  order: 40,
  items: [{ label: 'Annotations', to: '/project/$teamId/annotations', icon: MessageSquareText, keywords: 'notes releases' }],
}
