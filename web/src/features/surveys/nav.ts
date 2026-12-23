import { MessageCircleQuestion } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Release',
  order: 30,
  items: [{ label: 'Surveys', to: '/project/$teamId/surveys', icon: MessageCircleQuestion, keywords: 'nps feedback questions' }],
  commands: [{ label: 'New survey', to: '/project/$teamId/surveys/new', icon: MessageCircleQuestion }],
}
