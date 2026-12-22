import { MessageSquareText } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  items: [{ label: 'Annotations', to: '/project/$teamId/annotations', icon: MessageSquareText, keywords: 'notes releases' }],
}
