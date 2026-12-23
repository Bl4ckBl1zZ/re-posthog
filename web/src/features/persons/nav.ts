import { Users } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Data',
  order: 20,
  items: [{ label: 'Persons', to: '/project/$teamId/persons', icon: Users, keywords: 'people users groups' }],
}
