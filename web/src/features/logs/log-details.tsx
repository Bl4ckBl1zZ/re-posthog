import { useNavigate } from '@tanstack/react-router'
import { Copy, Link2, ScanSearch, Waypoints } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { CodeBlock, CopyButton } from '@/components/code-block'
import { Switch } from '@/components/switch'
import { Tabs } from '@/components/tabs'
import { PersonName } from '@/features/persons/person-card'
import { RecordingButton } from '@/features/replay/recording-dialog'

import { copy, type LogContext, pretty, useIdentity, useLogLink } from './actions'
import type { Log } from './api'
import { type AttributeActions, AttributeList } from './attributes'
import { Drawer } from './drawer'
import { formatLogTime, isSet } from './format'
import { RelatedErrors, useErrorCount } from './related-errors'
import { ContextMenu } from './row-actions'
import { isFlag, useStored } from './stored'
import { COLOURS } from './volume-chart'

/** Texts that are JSON become JSON, so that the whole log can be read. */
const opened = (values: Record<string, string>) =>
  Object.fromEntries(
    Object.entries(values).map(([key, value]) => {
      const text = pretty(value)
      return [key, text === null ? value : (JSON.parse(text) as unknown)]
    }),
  )

const rawOf = ({ live_logs_checkpoint: _, ...log }: Log, isParsed: boolean) =>
  JSON.stringify(
    isParsed
      ? {
          ...log,
          body: opened({ body: log.body }).body,
          attributes: opened(log.attributes),
          resource_attributes: opened(log.resource_attributes),
        }
      : log,
    null,
    2,
  )

export function LogDrawer({
  log,
  timeZone,
  actions,
  onContext,
  onClose,
}: {
  log: Log | null
  timeZone: string
  actions: AttributeActions
  onContext: (context: LogContext) => void
  onClose: () => void
}) {
  const linkOf = useLogLink()
  const { session } = useIdentity(log)
  return (
    <Drawer
      name="log"
      share={0.5}
      open={log !== null}
      onClose={onClose}
      title="Log details"
      actions={
        log && (
          <>
            <IconButton label="Copy log" icon={<Copy size={16} aria-hidden />} onClick={() => copy(rawOf(log, false), 'log')} />
            <IconButton label="Copy link to log" icon={<Link2 size={16} aria-hidden />} onClick={() => copy(linkOf(log), 'link')} />
            <ContextMenu
              log={log}
              session={session}
              onContext={onContext}
              trigger={<IconButton label="View in context" icon={<ScanSearch size={16} aria-hidden />} />}
            />
          </>
        )
      }
    >
      {log && <Details key={log.uuid} log={log} timeZone={timeZone} actions={actions} />}
    </Drawer>
  )
}

function Details({ log, timeZone, actions }: { log: Log; timeZone: string; actions: AttributeActions }) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const [tab, setTab] = useState<'details' | 'raw' | 'errors'>('details')
  const [isParsed, setParsed] = useStored('raw-parsed', true, isFlag)
  const { session, person } = useIdentity(log)
  const around = { time: log.timestamp, trace_id: log.trace_id, span_id: log.span_id, session }
  const errors = useErrorCount(around)
  const message = pretty(log.body) ?? (log.body || log.event_name)
  const raw = rawOf(log, isParsed)
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-x-6 gap-y-2">
        <span>
          <span className="block text-xs text-muted">Timestamp</span>
          <span className="font-mono text-xs tabular-nums">{formatLogTime(log.timestamp, timeZone)}</span>
        </span>
        <span>
          <span className="block text-xs text-muted">Severity</span>
          <span className="flex items-center gap-1.5">
            <span aria-hidden className="size-2 rounded-full" style={{ background: COLOURS[log.severity_text] ?? COLOURS.trace }} />
            {log.severity_text}
          </span>
        </span>
        {log.service_name !== '' && (
          <span>
            <span className="block text-xs text-muted">Service</span>
            {log.service_name}
          </span>
        )}
        {person && (
          <span>
            <span className="block text-xs text-muted">Person</span>
            <PersonName person={{ distinctId: person }} />
          </span>
        )}
        <span className="ml-auto flex items-center gap-1">
          {isSet(log.trace_id) && (
            <Button
              size="sm"
              icon={<Waypoints size={14} aria-hidden />}
              onClick={() =>
                void navigate({
                  to: '/project/$teamId/traces',
                  params: { teamId },
                  search: { trace: log.trace_id, span: isSet(log.span_id) ? log.span_id : undefined, ts: log.timestamp },
                })
              }
            >
              View trace
            </Button>
          )}
          {session && <RecordingButton sessionId={session} at={log.timestamp} label="View recording" />}
        </span>
      </div>
      <Tabs
        label="Parts of the log"
        value={tab}
        onChange={setTab}
        tabs={[
          {
            value: 'details',
            label: 'Details',
            content: (
              <div className="flex flex-col gap-4">
                <CodeBlock label="Log message" code={message} />
                <AttributeList
                  title="Log attributes"
                  values={log.attributes}
                  type="log_attribute"
                  at={log.timestamp}
                  actions={actions}
                  empty="This log has no attributes."
                />
                <AttributeList
                  title="Resource attributes"
                  values={log.resource_attributes}
                  type="log_resource_attribute"
                  at={log.timestamp}
                  actions={actions}
                />
              </div>
            ),
          },
          {
            value: 'raw',
            label: 'Raw',
            content: (
              <div className="flex flex-col gap-3">
                <div className="flex items-center justify-between">
                  <Switch label="JSON parse all fields" checked={isParsed} onChange={setParsed} />
                  <CopyButton text={raw} label="Copy raw" />
                </div>
                <CodeBlock label="Raw log" code={raw} />
              </div>
            ),
          },
          {
            value: 'errors',
            label: errors ? `Related errors (${errors})` : 'Related errors',
            content: <RelatedErrors around={around} />,
          },
        ]}
      />
    </div>
  )
}
