import { Globe } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Analyse',
  order: 30,
  items: [
    {
      label: 'Web analytics',
      to: '/project/$teamId/web',
      icon: Globe,
      keywords: 'visitors pages referrers utm bounce rate web vitals live users channels sessions visits',
    },
  ],
}
