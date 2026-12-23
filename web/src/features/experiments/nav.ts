import { FlaskConical } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Release',
  order: 20,
  items: [
    { label: 'Experiments', to: '/project/$teamId/experiments', icon: FlaskConical, keywords: 'a/b test variants holdout' },
  ],
  commands: [{ label: 'New experiment', to: '/project/$teamId/experiments/new', icon: FlaskConical }],
}
