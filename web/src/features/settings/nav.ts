import { Settings } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

import { SECTIONS } from './sections'

export const nav: FeatureNav = {
  section: 'footer',
  order: 10,
  items: [
    {
      label: 'Settings',
      to: '/project/$teamId/settings',
      icon: Settings,
      keywords: SECTIONS.map(({ group }) => group).join(' '),
    },
  ],
  commands: SECTIONS.map(({ label, to, keywords }) => ({ label, to, icon: Settings, keywords: `settings ${keywords}` })),
}
