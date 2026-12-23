import { linkOptions } from '@tanstack/react-router'

import type { NavItem } from './app/nav'

/** Checked by `tsc`, never run: links to pages that do not exist must not compile. */
export const checks = [
  linkOptions({ to: '/project/$teamId/insights', params: { teamId: 1 } }),
  // @ts-expect-error there is no such page
  linkOptions({ to: '/project/$teamId/nowhere', params: { teamId: 1 } }),
  // @ts-expect-error the project is missing
  linkOptions({ to: '/project/$teamId/insights' }),
]

// @ts-expect-error there is no such page
export const to: NavItem['to'] = '/project/$teamId/nowhere'
