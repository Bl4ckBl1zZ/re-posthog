import { ChevronRight, X } from 'lucide-react'
import type { ReactNode } from 'react'

import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { IconButton } from '@/components/button'
import { Panel } from '@/components/page'
import { Select } from '@/components/select'
import { EventPicker } from '@/components/series/event-picker'
import { plural } from '@/lib/format'
import { eventLabel } from '@/lib/labels'

import { FlagChoice } from './flag-choice'
import { PatternList } from './pattern-list'
import { between, SavedField } from './saved-field'
import { recordsAll, type Values } from './settings'
import { GroupsEditor } from './trigger-groups-editor'
import type { Save } from './use-settings'

interface TriggersProps {
  values: Values
  save: Save
  disabled: boolean
}

/** When a recording starts, and where there is none. */
export function Triggers({ values, save, disabled }: TriggersProps) {
  const { groups, blockedUrls } = values
  const hasGroups = groups !== null && groups.length > 0
  const older = <Conditions values={values} save={save} disabled={disabled} />
  return (
    <Panel title="Recording conditions" description="Say when recordings start and stop, by address, event, feature flag or a share of all sessions. Web and mobile share these settings.">
      <div className="flex flex-col gap-6">
        <GroupsEditor values={values} save={save} disabled={disabled} />
        <section aria-label="Recording exclusions" className="flex flex-col gap-2">
          <h3 className="font-semibold">Recording exclusions</h3>
          <Part title="Blocked addresses" status={blockedUrls.length > 0 ? plural(blockedUrls.length, 'pattern') : 'Not configured'}>
            <PatternList
              label="Pause on these pages"
              hint="A recording pauses while somebody is on a page whose address fits one of these regular expressions. This counts for groups and for the older conditions."
              patterns={blockedUrls}
              onChange={(next) => save({ blockedUrls: next })}
              disabled={disabled}
            />
          </Part>
        </section>
        {hasGroups ? (
          <details className="group/older rounded-md border border-line">
            <summary className="flex cursor-pointer list-none items-center gap-1.5 px-3 py-2 font-semibold">
              <ChevronRight size={14} aria-hidden className="shrink-0 transition-transform group-open/older:rotate-90" />
              Older recording conditions
              <span className="text-xs font-normal text-muted">Only for SDKs that do not know groups yet</span>
            </summary>
            <div className="border-t border-line p-3">{older}</div>
          </details>
        ) : (
          older
        )}
      </div>
    </Panel>
  )
}

/** One condition that is closed until somebody wants to change it, with what it is set to. */
function Part({ title, status, children }: { title: string; status: string; children: ReactNode }) {
  return (
    <details className="group/part rounded-md border border-line">
      <summary className="flex cursor-pointer list-none items-center gap-1.5 px-3 py-2">
        <ChevronRight size={14} aria-hidden className="shrink-0 transition-transform group-open/part:rotate-90" />
        <span className="flex-1 font-medium">{title}</span>
        <span className="text-xs text-muted">{status}</span>
      </summary>
      <div className="flex flex-col gap-3 border-t border-line p-3">{children}</div>
    </details>
  )
}

/** The conditions that count without groups. */
function Conditions({ values, save, disabled }: TriggersProps) {
  const teamId = useTeamId()
  const { triggerUrls, events, flag, match, sample, minimum, enabled } = values
  return (
    <div className="flex flex-col gap-4">
      {enabled ? <Summary values={values} /> : <Banner tone="warning">Recording is off. Switch it on above.</Banner>}
      <div className="flex flex-wrap items-center gap-2">
        Start when
        <Select
          inline
          aria-label="How many conditions must fit"
          value={match}
          options={[
            { value: 'all', label: 'all' },
            { value: 'any', label: 'any' },
          ]}
          onChange={(next) => save({ match: next })}
          disabled={disabled}
        />
        of the conditions below fit
      </div>
      {recordsAll(values) && (
        <Banner tone="warning">
          With “any” and a share of 100 percent, every session is recorded, whatever the other conditions are. Choose “all”, or a smaller share.
        </Banner>
      )}
      <section aria-label="Conditions" className="flex flex-col gap-2">
        <h3 className="font-semibold">Conditions</h3>
        <Part title="Address fits" status={triggerUrls.length > 0 ? plural(triggerUrls.length, 'pattern') : 'Not configured'}>
          <PatternList
            label="Start on these pages"
            hint="A recording only starts once somebody visits a page whose address fits one of these regular expressions."
            patterns={triggerUrls}
            onChange={(next) => save({ triggerUrls: next })}
            disabled={disabled}
          />
        </Part>
        <Part title="Event sent" status={events.length > 0 ? plural(events.length, 'event') : 'Not configured'}>
          <p className="text-xs text-muted">A recording starts when one of these events is sent.</p>
          {events.length > 0 && (
            <ul className="flex flex-wrap gap-1.5">
              {events.map((name) => (
                <li key={name} className="flex items-center rounded-md bg-sunken pl-2">
                  <span title={name}>{eventLabel(name)}</span>
                  {!disabled && (
                    <IconButton size="sm" label={`Remove ${eventLabel(name)}`} icon={<X size={14} aria-hidden />} onClick={() => save({ events: events.filter((item) => item !== name) })} />
                  )}
                </li>
              ))}
            </ul>
          )}
          {!disabled && (
            <EventPicker
              // Empty again after each choice.
              key={events.length}
              teamId={teamId}
              aria-label="Add an event"
              value={null}
              onlyNamed
              onlyEvents
              onChange={(entity) => {
                const name = entity.type === 'event' ? entity.event : null
                if (name !== null && !events.includes(name)) save({ events: [...events, name] })
              }}
            />
          )}
        </Part>
        <Part title="Feature flag" status={flag === null ? 'Not configured' : flag.variant ? `${flag.key}: ${flag.variant}` : flag.key}>
          <FlagChoice
            label="Only record when this flag is on"
            hint="A flag that is off or deleted stops this condition."
            flag={flag}
            onChange={(next) => save({ flag: next })}
            withVariant
            disabled={disabled}
          />
        </Part>
      </section>
      <section aria-label="Limits" className="flex flex-col gap-2">
        <h3 className="font-semibold">Recording limits</h3>
        <Part title="Share of sessions" status={`${sample}%${Number(sample) === 100 ? ' (default)' : ''}`}>
          <SavedField
            label="Share of sessions (percent)"
            hint="100 records every session, 50 about half of them."
            type="number"
            min={0}
            max={100}
            step="any"
            value={sample}
            problem={between(0, 100)}
            onSave={(next) => save({ sample: next })}
            disabled={disabled}
          />
        </Part>
        <Part title="Shortest session" status={Number(minimum) === 0 ? 'No minimum' : `${minimum} s`}>
          <SavedField
            label="Shortest session (seconds)"
            hint="Shorter ones are not sent. The browser can lose this count when a page is loaded again."
            type="number"
            min={0}
            max={30}
            step="any"
            value={minimum}
            problem={between(0, 30)}
            onSave={(next) => save({ minimum: next })}
            disabled={disabled}
          />
        </Part>
      </section>
    </div>
  )
}

/** The whole of it in one sentence. */
function Summary({ values: { triggerUrls, events, flag, match, sample, minimum } }: { values: Values }) {
  const conditions = [
    ...(triggerUrls.length > 0 ? ['the address fits'] : []),
    ...(events.length > 0 ? ['an event is sent'] : []),
    ...(flag === null ? [] : [`the flag ${flag.key} is on`]),
    ...(Number(sample) < 100 ? [`it is one of ${sample}% of all sessions`] : []),
  ]
  const when = conditions.length === 0 ? 'Every session is recorded' : `A session is recorded if ${conditions.join(match === 'any' ? ' or ' : ' and ')}`
  return (
    <Banner>
      {when}
      {Number(minimum) > 0 && `, once it is longer than ${minimum} seconds`}.
    </Banner>
  )
}
