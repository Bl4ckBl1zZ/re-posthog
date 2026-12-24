import { Ellipsis, ExternalLink } from 'lucide-react'

import { IconButton } from '@/components/button'
import { Menu, MenuItem } from '@/components/menu'

import { pathsAround } from './actors'
import { newInsightLink } from './links'
import type { InsightQuery } from './query'

/** The ways of people before, between and after the steps of a funnel. Each opens beside this page. */
export function FunnelMenu({ teamId, query, step }: { teamId: number; query: InsightQuery; step: number }) {
  const links = [...pathsAround(query, step + 1), ...(step > 0 ? pathsAround(query, -(step + 1)) : [])]
  if (links.length === 0) return null
  return (
    <Menu align="end" trigger={<IconButton size="sm" label={`Paths around step ${step + 1}`} icon={<Ellipsis size={14} aria-hidden />} />}>
      {links.map(({ label, query: paths }) => (
        <MenuItem key={label} icon={<ExternalLink size={14} aria-hidden />} onSelect={() => window.open(newInsightLink(teamId, paths), '_blank', 'noopener')}>
          {label}
        </MenuItem>
      ))}
    </Menu>
  )
}
