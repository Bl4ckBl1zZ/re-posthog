import { useNavigate } from '@tanstack/react-router'
import { Ellipsis, Pencil, Trash2 } from 'lucide-react'

import { useTeamId } from '@/app/session'
import { AppLink } from '@/components/app-link'
import { Badge } from '@/components/badge'
import { IconButton } from '@/components/button'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'

import { keepDraft, useDraft } from './draft'
import { ICONS } from './kinds'
import { newInsightLink } from './links'
import { describeQuery, typeOf } from './query'

/** A new insight that was never saved, on top of the list. */
export function DraftRow() {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const draft = useDraft(teamId)
  if (!draft) return null
  const Icon = ICONS[typeOf(draft.query)]
  const href = newInsightLink(teamId, draft.query, { name: draft.name || undefined })
  return (
    <div role="group" aria-label="Unsaved insight" className="flex items-center gap-3 border-b border-line bg-warning-soft px-3 py-2">
      <Icon size={18} aria-hidden className="shrink-0 text-muted" />
      <div className="min-w-0 flex-1">
        <span className="flex items-center gap-2">
          <AppLink href={href} className="truncate font-medium italic hover:underline">
            {draft.name || describeQuery(draft.query)}
          </AppLink>
          <Badge tone="warning">Draft</Badge>
        </span>
        <p className="text-xs text-muted">Unsaved changes, only stored in this browser</p>
      </div>
      <Menu align="end" trigger={<IconButton size="sm" label="Actions of the draft" icon={<Ellipsis size={14} aria-hidden />} />}>
        <MenuItem icon={<Pencil size={14} aria-hidden />} onSelect={() => void navigate({ href } as Parameters<typeof navigate>[0])}>
          Continue editing
        </MenuItem>
        <MenuSeparator />
        <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => keepDraft(teamId, null)}>
          Discard draft
        </MenuItem>
      </Menu>
    </div>
  )
}
