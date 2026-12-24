import { Pencil, Plus, Trash2, X } from 'lucide-react'
import { Fragment, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { describeFilter, PropertyFilterEditor } from '@/components/property-filter'
import { Select } from '@/components/select'
import { EventPicker } from '@/components/series/event-picker'
import { eventLabel } from '@/lib/labels'

import type { TriggerGroup } from './api'
import { FlagChoice } from './flag-choice'
import { PatternList } from './pattern-list'
import type { Values } from './settings'
import { flagName, fromDraft, fromTriggers, type GroupDraft, hasTriggers, newDraft, problemOf, recordAll, toDraft } from './trigger-groups'
import type { Save } from './use-settings'

interface GroupsEditorProps {
  values: Values
  save: Save
  disabled: boolean
}

/** Several sets of conditions, each with its own share of sessions. One that fits is enough. */
export function GroupsEditor({ values, save, disabled }: GroupsEditorProps) {
  const groups = values.groups ?? []
  /** Its place in the list, or a new one. */
  const [editing, setEditing] = useState<number | 'new' | null>(null)
  const [deleting, setDeleting] = useState<number | null>(null)
  const [dialog, setDialog] = useState<'migrate' | 'stop' | null>(null)
  const isOnly = groups.length === 1
  const store = (next: TriggerGroup[] | null) => {
    save({ groups: next })
    setEditing(null)
    setDeleting(null)
    setDialog(null)
  }
  const preview = dialog === 'migrate' ? fromTriggers(values) : []
  const name = deleting === null ? '' : toDraft(groups[deleting] ?? {}).name || 'This group'
  return (
    <section aria-label="Trigger groups" className="flex flex-col gap-3">
      <div className="flex flex-wrap items-start gap-2">
        <div className="min-w-48 flex-1">
          <h3 className="font-semibold">Trigger groups</h3>
          <p className="text-xs text-muted">
            Sets of conditions, each with its own share of sessions. A recording starts if one of the groups fits. The web SDK and recent mobile SDKs then do not look at the older conditions.
          </p>
        </div>
        {editing === null && !disabled && (
          <div className="flex flex-wrap gap-2">
            {groups.length === 0 && hasTriggers(values) && (
              <Button size="sm" onClick={() => setDialog('migrate')}>
                Make groups from the older conditions
              </Button>
            )}
            {groups.length > 0 && (
              <Button size="sm" variant="ghost" onClick={() => setDialog('stop')}>
                Stop using groups
              </Button>
            )}
            <Button size="sm" icon={<Plus size={14} aria-hidden />} onClick={() => setEditing('new')}>
              Add group
            </Button>
          </div>
        )}
      </div>
      {editing === 'new' && <GroupForm onSave={(group) => store([...groups, group])} onCancel={() => setEditing(null)} />}
      {groups.length === 0 && editing !== 'new' ? (
        <div className="rounded-md border border-dashed border-line px-4 py-6 text-center">
          <p className="font-medium">No trigger groups</p>
          <p className="text-muted">
            {hasTriggers(values) ? 'The older conditions below count.' : 'Add a group to only record some of the sessions.'}
          </p>
        </div>
      ) : (
        <div className="flex flex-col gap-2">
          {groups.map((group, index) => (
            <Fragment key={group.id ?? index}>
              {index > 0 && <p className="text-center text-xs font-semibold text-muted">OR</p>}
              {editing === index ? (
                <GroupForm group={group} onSave={(next) => store(groups.with(index, next))} onCancel={() => setEditing(null)} />
              ) : (
                <GroupCard group={group} disabled={disabled} onEdit={() => setEditing(index)} onDelete={() => setDeleting(index)} />
              )}
            </Fragment>
          ))}
        </div>
      )}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(open) => !open && setDeleting(null)}
        title={isOnly ? 'Delete the last trigger group?' : 'Delete this trigger group?'}
        confirmLabel={isOnly ? 'Delete and record all sessions' : 'Delete group'}
        onConfirm={() => store(isOnly ? [recordAll()] : groups.filter((_, index) => index !== deleting))}
      >
        {isOnly
          ? `“${name}” is the only group. A group that records all sessions takes its place, so that the older conditions do not come back. To record less, change the group. To record nothing, switch recording off.`
          : `“${name}” is gone for good.`}
      </ConfirmDialog>
      <ConfirmDialog
        open={dialog === 'stop'}
        onOpenChange={(open) => !open && setDialog(null)}
        title="Stop using trigger groups?"
        confirmLabel="Delete all groups"
        onConfirm={() => store(null)}
      >
        All groups are deleted, and the older conditions decide again what is recorded.
      </ConfirmDialog>
      <Dialog
        open={dialog === 'migrate'}
        onOpenChange={(open) => !open && setDialog(null)}
        title="Make groups from the older conditions"
        description="These groups record the same sessions. The older conditions stay for SDKs that do not know groups."
      >
        <div className="flex flex-col gap-3">
          {preview.map((group, index) => (
            <GroupCard key={index} group={group} disabled />
          ))}
          <DialogActions>
            <Button onClick={() => setDialog(null)}>Cancel</Button>
            <Button variant="primary" onClick={() => store(preview)}>
              Create {preview.length === 1 ? 'group' : `${preview.length} groups`}
            </Button>
          </DialogActions>
        </div>
      </Dialog>
    </section>
  )
}

interface GroupCardProps {
  group: TriggerGroup
  disabled: boolean
  onEdit?: () => void
  onDelete?: () => void
}

function GroupCard({ group, disabled, onEdit, onDelete }: GroupCardProps) {
  const draft = toDraft(group)
  const { events, urls, match, sample, minimum } = draft
  const flag = flagName(draft.flag)
  const name = draft.name || 'Group without name'
  const join = match === 'any' ? 'or' : 'and'
  const rows = [
    ...(events.length > 0 ? [{ title: 'Events', items: events.map((event) => [eventLabel(event.name), ...event.properties.map(describeFilter)].join(', ')) }] : []),
    ...(urls.length > 0 ? [{ title: 'Addresses', items: urls }] : []),
    ...(flag === null ? [] : [{ title: 'Feature flag', items: [flag] }]),
  ]
  return (
    <article aria-label={name} className="rounded-md border border-line p-3">
      <div className="flex flex-wrap items-center gap-2">
        <h4 className="min-w-0 truncate font-medium">{name}</h4>
        <Badge>{sample}%</Badge>
        {Number(minimum) > 0 && <Badge>from {minimum} s</Badge>}
        <span className="flex-1" />
        {!disabled && (
          <>
            <IconButton size="sm" label={`Edit ${name}`} icon={<Pencil size={14} aria-hidden />} onClick={onEdit} />
            <IconButton size="sm" label={`Delete ${name}`} icon={<Trash2 size={14} aria-hidden />} onClick={onDelete} />
          </>
        )}
      </div>
      {rows.length === 0 ? (
        <p className="mt-1 text-muted">Fits every session.</p>
      ) : (
        <dl className="mt-2 flex flex-col gap-1">
          {rows.map(({ title, items }, index) => (
            <div key={title} className="flex flex-wrap items-baseline gap-1.5">
              <dt className="text-xs text-muted">
                {index > 0 && `${join} `}
                {title}
              </dt>
              {items.map((item) => (
                <dd key={item} className="rounded-sm bg-sunken px-1.5 py-0.5 text-xs wrap-anywhere">
                  {item}
                </dd>
              ))}
            </div>
          ))}
        </dl>
      )}
    </article>
  )
}

function GroupForm({ group, onSave, onCancel }: { group?: TriggerGroup; onSave: (group: TriggerGroup) => void; onCancel: () => void }) {
  const teamId = useTeamId()
  const [draft, setDraft] = useState<GroupDraft>(() => (group ? toDraft(group) : newDraft()))
  const edit = (change: Partial<GroupDraft>) => setDraft({ ...draft, ...change })
  const { events, urls } = draft
  const flag = flagName(draft.flag)
  const problem = problemOf(draft)
  return (
    <section aria-label={group ? `Edit ${draft.name || 'group'}` : 'New trigger group'} className="flex flex-col gap-4 rounded-md border border-line p-4">
      <TextField label="Group name" placeholder="Such as Errors, or Tests of the checkout" autoFocus autoComplete="off" value={draft.name} onValueChange={(name) => edit({ name })} />
      <div className="grid gap-4 sm:grid-cols-2">
        <TextField label="Share of sessions (percent)" type="number" min={0} max={100} step="any" value={draft.sample} onValueChange={(sample) => edit({ sample })} />
        <TextField label="Shortest session (seconds)" type="number" min={0} max={30} step="any" value={draft.minimum} onValueChange={(minimum) => edit({ minimum })} />
      </div>
      <Field label="Start when">
        <Select
          options={[
            { value: 'any', label: 'Any condition fits' },
            { value: 'all', label: 'All conditions fit' },
          ]}
          value={draft.match}
          onChange={(match) => edit({ match })}
        />
      </Field>
      <h4 className="border-t border-line pt-3 font-semibold">Conditions</h4>
      <section aria-label="Events" className="flex flex-col gap-2">
        <h5 className="font-medium">Events</h5>
        {events.map((event, index) => (
          <div key={event.name} className="flex flex-col gap-2 rounded-md bg-sunken p-2">
            <div className="flex items-center">
              <span className="min-w-0 flex-1 truncate" title={event.name}>
                {eventLabel(event.name)}
              </span>
              <IconButton
                size="sm"
                label={`Remove ${eventLabel(event.name)}`}
                icon={<X size={14} aria-hidden />}
                onClick={() => edit({ events: events.filter((_, other) => other !== index) })}
              />
            </div>
            <PropertyFilterEditor
              teamId={teamId}
              types={['event', 'person']}
              filters={event.properties}
              onChange={(properties) => edit({ events: events.with(index, { ...event, properties }) })}
            />
          </div>
        ))}
        <EventPicker
          key={events.length}
          teamId={teamId}
          aria-label="Add an event"
          value={null}
          onlyNamed
          onlyEvents
          onChange={(entity) => {
            const name = entity.type === 'event' ? entity.event : null
            if (name !== null && !events.some((event) => event.name === name)) edit({ events: [...events, { name, properties: [] }] })
          }}
        />
      </section>
      <PatternList
        label="Addresses or names of screens"
        hint="Regular expressions. One fits if somebody visits such a page (web) or screen (mobile) at any time of the session."
        patterns={urls}
        onChange={(next) => edit({ urls: next })}
      />
      <FlagChoice label="Feature flag" flag={null} flagKey={flag} onChange={(next) => edit({ flag: next?.key ?? null })} />
      {events.length === 0 && urls.length === 0 && flag === null && <Banner>Without a condition, the group fits every session.</Banner>}
      <DialogActions>
        <Button onClick={onCancel}>Cancel</Button>
        <Button variant="primary" disabledReason={problem} onClick={() => onSave(fromDraft(draft, group))}>
          Save group
        </Button>
      </DialogActions>
    </section>
  )
}
