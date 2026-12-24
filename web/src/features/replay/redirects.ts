import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['recordings', 'replay'],
  ['recordings/recent', 'replay'],
  ['recordings/playlists', 'replay/playlists'],
  ['recordings/playlists/:id', 'replay/playlists/:id'],
  ['recordings/kiosk', 'replay/kiosk'],
  ['recordings/settings', 'replay/settings'],
  ['recordings/:id', 'replay/:id'],
  ['replay/home', 'replay'],
  ['replay/recent', 'replay'],
  ['session_recordings/:id', 'replay/:id'],
]
