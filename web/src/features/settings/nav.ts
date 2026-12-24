import { Filter, Settings } from 'lucide-react'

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
      keywords: 'project organisation account',
    },
  ],
  commands: [
    {
      label: 'Event ingestion filtering',
      to: '/project/$teamId/data-management/event-filtering',
      icon: Filter,
      keywords: 'drop events filter noise robots bots distinct id data pipelines',
    },
    ...SECTIONS.map(({ level, label, to, keywords, settings }) => ({
      // "General" and "Customization" stand there more than once.
      label: `${label} (${level === 'You' ? 'your settings' : `${level.toLowerCase()} settings`})`,
      to,
      icon: Settings,
      keywords: ['settings', keywords, ...settings.flatMap(({ title, keywords: more }) => [title, more])].join(' '),
    })),
  ],
}
