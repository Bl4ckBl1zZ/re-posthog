import { CirclePlay, ListVideo, Settings } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Observe',
  order: 10,
  items: [{ label: 'Session replay', to: '/project/$teamId/replay', icon: CirclePlay, keywords: 'recordings video' }],
  commands: [
    { label: 'Replay playlists', to: '/project/$teamId/replay/playlists', icon: ListVideo, keywords: 'recordings collections' },
    { label: 'Recording settings', to: '/project/$teamId/replay/settings', icon: Settings, keywords: 'replay masking privacy' },
  ],
}
