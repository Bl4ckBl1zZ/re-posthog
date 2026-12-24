import { CirclePlay, ListVideo, MonitorPlay, Settings } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Observe',
  order: 10,
  items: [{ label: 'Session replay', to: '/project/$teamId/replay', icon: CirclePlay, keywords: 'recordings video' }],
  commands: [
    { label: 'Replay collections', to: '/project/$teamId/replay/playlists', icon: ListVideo, keywords: 'recordings playlists watch history shared' },
    { label: 'Replay kiosk', to: '/project/$teamId/replay/kiosk', icon: MonitorPlay, keywords: 'recordings screen wall loop' },
    { label: 'Recording settings', to: '/project/$teamId/replay/settings', icon: Settings, keywords: 'replay masking privacy triggers' },
  ],
}
