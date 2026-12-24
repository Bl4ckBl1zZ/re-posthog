import { Braces, ChevronLeft, ChevronRight, Copy, Link2, Maximize2, Pin, PinOff, ScanSearch, Waypoints } from 'lucide-react'
import type { ReactElement } from 'react'
import { useNavigate } from '@tanstack/react-router'

import { useTeamId } from '@/app/session'
import { IconButton } from '@/components/button'
import { Menu, MenuItem } from '@/components/menu'
import { RecordingButton } from '@/features/replay/recording-dialog'

import { contextsOf, copy, type LogContext, pretty, useIdentity, useLogLink } from './actions'
import type { Log } from './api'
import { isSet } from './format'

export interface RowActionProps {
  isPinned: boolean
  isPretty: boolean
  isWrapped: boolean
  onOpen: () => void
  onPretty: () => void
  onPin: () => void
  onContext: (context: LogContext) => void
  onScroll: (by: number) => void
}

/** What can be done with a row without opening it. Shown on the row that the pointer or the cursor is at. */
export function RowActions({ log, isPinned, isPretty, isWrapped, onOpen, onPretty, onPin, onContext, onScroll }: RowActionProps & { log: Log }) {
  const linkOf = useLogLink()
  const teamId = useTeamId()
  const navigate = useNavigate()
  const { session } = useIdentity(log)
  const canPrettify = pretty(log.body) !== null
  return (
    <span className="flex items-center rounded-md border border-line bg-raised shadow-popup">
      {!isWrapped && (
        <>
          <IconButton size="sm" label="Scroll left" icon={<ChevronLeft size={14} aria-hidden />} onClick={() => onScroll(-1)} />
          <IconButton size="sm" label="Scroll right" icon={<ChevronRight size={14} aria-hidden />} onClick={() => onScroll(1)} />
        </>
      )}
      <IconButton size="sm" label="View log details" icon={<Maximize2 size={14} aria-hidden />} onClick={onOpen} />
      <IconButton
        size="sm"
        label={canPrettify ? 'Prettify JSON' : 'This log is not JSON'}
        aria-pressed={isPretty}
        disabled={!canPrettify}
        icon={<Braces size={14} aria-hidden />}
        onClick={onPretty}
      />
      <IconButton
        size="sm"
        label={isPinned ? 'Unpin log' : 'Pin log'}
        icon={isPinned ? <PinOff size={14} aria-hidden /> : <Pin size={14} aria-hidden />}
        onClick={onPin}
      />
      <IconButton size="sm" label="Copy log" icon={<Copy size={14} aria-hidden />} onClick={() => copy(log.body || JSON.stringify(log.attributes), 'log')} />
      <IconButton size="sm" label="Copy link to log" icon={<Link2 size={14} aria-hidden />} onClick={() => copy(linkOf(log), 'link')} />
      <ContextMenu
        log={log}
        session={session}
        onContext={onContext}
        trigger={<IconButton size="sm" label="View in context" icon={<ScanSearch size={14} aria-hidden />} />}
      />
      {isSet(log.trace_id) && (
        <IconButton
          size="sm"
          label="View trace"
          icon={<Waypoints size={14} aria-hidden />}
          onClick={() =>
            void navigate({
              to: '/project/$teamId/traces',
              params: { teamId },
              search: { trace: log.trace_id, span: isSet(log.span_id) ? log.span_id : undefined, ts: log.timestamp },
            })
          }
        />
      )}
      {session !== null && <RecordingButton sessionId={session} at={log.timestamp} />}
    </span>
  )
}

export function ContextMenu({
  log,
  session,
  trigger,
  onContext,
}: {
  log: Log
  session: string | null
  trigger: ReactElement
  onContext: (context: LogContext) => void
}) {
  return (
    <Menu align="end" trigger={trigger}>
      {contextsOf(log, session).map((context) => (
        <MenuItem key={context.label} onSelect={() => onContext(context)}>
          {context.label}
        </MenuItem>
      ))}
    </Menu>
  )
}
