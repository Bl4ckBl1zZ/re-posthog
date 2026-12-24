import { Building2, Users } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Data',
  order: 20,
  items: [{ label: 'Persons', to: '/project/$teamId/persons', icon: Users, covers: ['persons', 'person', 'groups'], keywords: 'people users' }],
  commands: [{ label: 'Groups', to: '/project/$teamId/groups', icon: Building2, keywords: 'companies organizations accounts' }],
}
