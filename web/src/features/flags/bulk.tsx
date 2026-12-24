import { useQueryClient } from '@tanstack/react-query'
import { Archive, Check, FolderInput, Tags, Trash2, TriangleAlert, X } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { BulkBar } from '@/components/bulk-bar'
import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Field } from '@/components/field'
import { RadioGroup } from '@/components/radio-group'
import { Checkbox } from '@/components/switch'
import { useProjectTags } from '@/components/tag-editor'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'

import {
  archiveFlags,
  copyFlag,
  deleteFlags,
  flagsKey,
  type FlagsQuery,
  type ManyChanged,
  matchingIds,
  tagFlags,
  updateFlag,
} from './api'
import { AskDialog } from './ask-dialog'

/** The server changes so many at once. */
const MOST = 500

/** All projects of the organisation by the id of their address, the own one left out. */
export function useOtherProjects() {
  const { team, organization } = useCurrentProject()
  const nameOf = (id: number) => {
    const target = organization.teams.find((item) => item.id === id)
    const siblings = organization.teams.filter((item) => item.project_id === target?.project_id).length
    const project = organization.projects.find((item) => item.id === target?.project_id)
    if (!target) return `Project ${id}`
    // An environment that is alone in its project needs no name of its own.
    return siblings > 1 ? `${project?.name ?? ''} – ${target.name}` : (project?.name ?? target.name)
  }
  const others = organization.teams.filter(({ id }) => id !== team.id).map(({ id }) => ({ value: String(id), label: nameOf(id) }))
  return { others: others.toSorted((a, b) => a.label.localeCompare(b.label)), nameOf }
}

interface FlagBulkBarProps {
  selected: Set<string>
  onSelect: (selected: Set<string>) => void
  /** Keys of the flags that are ticked, as far as the page knows them. */
  keyOf: (id: number) => string
  query: FlagsQuery
  /** Of all flags that fit, also on other pages. */
  count: number
  pageSize: number
  /** All of them are in the archive already. */
  isArchive: boolean
}

type Doing = 'copy' | 'tags' | 'archive' | 'delete'

export function FlagBulkBar({ selected, onSelect, keyOf, query, count, pageSize, isArchive }: FlagBulkBarProps) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const { others } = useOtherProjects()
  const [doing, setDoing] = useState<Doing | null>(null)
  const [result, setResult] = useState<{ title: string; answer: ManyChanged; undo?: () => Promise<unknown> } | null>(null)
  const ids = [...selected].map(Number)
  const [allIds, setAllIds] = useState<number[] | null>(null)
  const isAll = allIds !== null && ids.length === allIds.length && allIds.every((id) => selected.has(String(id)))
  const refresh = () => queryClient.invalidateQueries({ queryKey: flagsKey(teamId) })
  const selectAll = useMutation({
    mutationFn: () => matchingIds(teamId, query),
    onSuccess: (found) => {
      setAllIds(found.ids)
      onSelect(new Set(found.ids.map(String)))
    },
    onError: (error) => toast.error('The flags could not be found', error.message),
  })
  const done = (title: string, answer: ManyChanged, undo?: () => Promise<unknown>) => {
    setDoing(null)
    onSelect(new Set())
    void refresh()
    if (answer.failed.length > 0) setResult({ title, answer, ...(undo && { undo }) })
    else if (undo) toast.undo(title, undo)
    else toast.success(title)
  }
  const each = (answer: ManyChanged, change: Parameters<typeof updateFlag>[2]) => async () => {
    // One after the other: each one tells the SDKs.
    for (const { id } of answer.changed) await updateFlag(teamId, id, change)
    await refresh()
  }
  const archive = useMutation({
    mutationFn: () => archiveFlags(teamId, ids),
    onSuccess: (answer) => done(`${plural(answer.changed.length, 'flag')} archived`, answer, each(answer, { archived: false })),
  })
  const remove = useMutation({
    mutationFn: () => deleteFlags(teamId, ids),
    onSuccess: (answer) => done(`${plural(answer.changed.length, 'flag')} deleted`, answer, each(answer, { deleted: false })),
  })
  const open = (what: Doing) => {
    archive.reset()
    remove.reset()
    setDoing(what)
  }
  const tooMany = ids.length > MOST ? `Up to ${MOST} flags at once.` : undefined
  const cancel = <Button onClick={() => setDoing(null)}>Cancel</Button>
  return (
    <>
      <BulkBar count={ids.length} onClear={() => onSelect(new Set())}>
        {isAll && <span className="text-muted">All {ids.length} matching flags selected</span>}
        {!isAll && ids.length >= pageSize && count > ids.length && (
          <Button size="sm" loading={selectAll.isPending} onClick={() => selectAll.mutate()}>
            Select all {count} matching flags
          </Button>
        )}
        <Button
          size="sm"
          icon={<FolderInput size={14} aria-hidden />}
          disabledReason={others.length === 0 ? 'Your organization has only one project' : tooMany}
          onClick={() => open('copy')}
        >
          Copy to projects
        </Button>
        <Button size="sm" icon={<Tags size={14} aria-hidden />} disabledReason={tooMany} onClick={() => open('tags')}>
          Update tags
        </Button>
        {!isArchive && (
          <Button size="sm" icon={<Archive size={14} aria-hidden />} disabledReason={tooMany} onClick={() => open('archive')}>
            Archive selected
          </Button>
        )}
        <Button size="sm" variant="danger" icon={<Trash2 size={14} aria-hidden />} disabledReason={tooMany} onClick={() => open('delete')}>
          Delete selected
        </Button>
      </BulkBar>
      {doing === 'copy' && (
        <CopyManyDialog
          teamId={teamId}
          flags={ids.map((id) => ({ id, key: keyOf(id) }))}
          onClose={(copied) => {
            setDoing(null)
            if (copied) onSelect(new Set())
          }}
        />
      )}
      {doing === 'tags' && (
        <TagsDialog
          what="flag"
          count={ids.length}
          onClose={() => setDoing(null)}
          save={(action, tags) => tagFlags(teamId, { ids, action, tags })}
          onSaved={(answer) => done(`Tags of ${plural(answer.changed.length, 'flag')} updated`, answer)}
        />
      )}
      <AskDialog
        open={doing === 'archive'}
        onClose={() => setDoing(null)}
        title={`Archive ${plural(ids.length, 'flag')}?`}
        error={archive.error}
        actions={
          <>
            {cancel}
            <Button variant="primary" loading={archive.isPending} onClick={() => archive.mutate()}>
              Archive
            </Button>
          </>
        }
      >
        <p>Flags that are enabled are disabled first, so nobody gets them any more. Archived flags are hidden from the list, and you can bring them back.</p>
      </AskDialog>
      <AskDialog
        open={doing === 'delete'}
        onClose={() => setDoing(null)}
        title={`Delete ${plural(ids.length, 'feature flag')}?`}
        error={remove.error}
        actions={
          <>
            {cancel}
            <Button variant="danger" loading={remove.isPending} onClick={() => remove.mutate()}>
              Delete
            </Button>
          </>
        }
      >
        <p>
          Are you sure you want to delete {plural(ids.length, 'feature flag')}? Flags that something else needs are left out, and you
          can restore the others.
        </p>
      </AskDialog>
      {result && (
        <ResultDialog
          {...result}
          onClose={() => setResult(null)}
        />
      )}
    </>
  )
}

function ResultDialog({ title, answer, undo, onClose }: { title: string; answer: ManyChanged; undo?: () => Promise<unknown>; onClose: () => void }) {
  const back = useMutation({ mutationFn: () => undo?.() ?? Promise.resolve(), onSuccess: onClose })
  return (
    <AskDialog
      open
      onClose={onClose}
      title={title}
      error={back.error}
      actions={
        <>
          {undo && answer.changed.length > 0 && (
            <Button loading={back.isPending} onClick={() => back.mutate()}>
              Undo
            </Button>
          )}
          <Button variant="primary" onClick={onClose}>
            Done
          </Button>
        </>
      }
    >
      <Group icon={<X size={14} className="text-danger" aria-hidden />} title={`${plural(answer.failed.length, 'flag')} not changed`}>
        {answer.failed.map(({ id, key, reason }) => (
          <li key={id}>
            <code>{key ?? id}</code> <span className="text-muted">– {reason}</span>
          </li>
        ))}
      </Group>
    </AskDialog>
  )
}

function Group({ icon, title, children }: { icon: ReactNode; title: string; children: ReactNode }) {
  return (
    <section>
      <h3 className="flex items-center gap-1.5 font-medium">
        {icon}
        {title}
      </h3>
      <ul className="max-h-56 overflow-y-auto pl-5 text-xs">{children}</ul>
    </section>
  )
}

interface TagsDialogProps<Answer> {
  /** One of them, as in "flag". */
  what: string
  count: number
  onClose: () => void
  save: (action: 'add' | 'remove' | 'set', tags: string[]) => Promise<Answer>
  onSaved: (answer: Answer) => void
}

/** Changes the tags of many things at once. */
export function TagsDialog<Answer>({ what, count, onClose, save, onSaved }: TagsDialogProps<Answer>) {
  const known = useProjectTags(useTeamId())
  const [action, setAction] = useState<'add' | 'remove' | 'set'>('add')
  const [tags, setTags] = useState<string[]>([])
  const update = useMutation({ mutationFn: () => save(action, tags), onSuccess: onSaved })
  return (
    <AskDialog
      open
      onClose={onClose}
      title={`Update tags of ${plural(count, what)}`}
      error={update.error}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            loading={update.isPending}
            disabledReason={tags.length === 0 && action !== 'set' ? 'Choose at least one tag' : undefined}
            onClick={() => update.mutate()}
          >
            Update tags
          </Button>
        </>
      }
    >
      <RadioGroup
        label="Action"
        name="action"
        options={[
          { value: 'add', label: 'Add tags' },
          { value: 'remove', label: 'Remove tags' },
          { value: 'set', label: 'Replace all tags', hint: 'With no tags below, all are removed.' },
        ]}
        value={action}
        onChange={setAction}
      />
      <Field label="Tags">
        <MultiCombobox
          aria-label="Tags"
          placeholder="Choose or type tags"
          allowCustom={action !== 'remove'}
          options={(known.data ?? []).map((tag) => ({ value: tag, label: tag }))}
          values={tags}
          onChange={setTags}
          loading={known.isPending}
        />
      </Field>
    </AskDialog>
  )
}

interface Copied {
  fresh: { key: string; team: number }[]
  replaced: { key: string; team: number }[]
  failed: { key: string; team: number | null; reason: string }[]
  warnings: string[]
}

interface CopyManyProps {
  /** Of the flags. */
  teamId: number
  flags: { id: number; key: string }[]
  onClose: (copied: boolean) => void
}

/** Copies one flag after the other, so that a failure of one leaves the others alone. */
export function CopyManyDialog({ teamId, flags, onClose }: CopyManyProps) {
  const queryClient = useQueryClient()
  const { others, nameOf } = useOtherProjects()
  const [targets, setTargets] = useState<string[]>([])
  const [withSchedule, setWithSchedule] = useState(false)
  const [off, setOff] = useState(true)
  const [done, setDone] = useState(0)
  const copy = useMutation({
    mutationFn: async () => {
      const result: Copied = { fresh: [], replaced: [], failed: [], warnings: [] }
      for (const [index, { id, key }] of flags.entries()) {
        setDone(index)
        try {
          const { success, failed } = await copyFlag(teamId, id, {
            target_project_ids: targets.map(Number),
            disable_copied_flag: off,
            copy_schedule: withSchedule,
          })
          for (const { team_id: team, updated_existing: existed, flag_dependency_warnings: warnings } of success) {
            result[existed ? 'replaced' : 'fresh'].push({ key, team })
            result.warnings.push(...warnings.map((warning) => `${key}: ${warning}`))
          }
          result.failed.push(...failed.map(({ project_id: team, error_message: reason }) => ({ key, team, reason })))
        } catch (error) {
          result.failed.push({ key, team: null, reason: error instanceof Error ? error.message : 'It failed.' })
        }
      }
      return result
    },
    onSettled: () => queryClient.invalidateQueries({ queryKey: ['flags'] }),
  })
  const result = copy.data
  const title = result ? 'Copy results' : `Copy ${plural(flags.length, 'flag')} to other projects`
  const close = () => !copy.isPending && onClose(result !== undefined)
  if (result) {
    const list = (entries: { key: string; team: number }[]) =>
      entries.map(({ key, team }) => (
        <li key={`${key} ${team}`}>
          <code>{key}</code> <span className="text-muted">→ {nameOf(team)}</span>
        </li>
      ))
    return (
      <AskDialog
        open
        onClose={close}
        title={title}
        actions={
          <Button variant="primary" onClick={close}>
            Done
          </Button>
        }
      >
        {result.fresh.length > 0 && (
          <Group icon={<Check size={14} className="text-success" aria-hidden />} title={`Copied ${plural(result.fresh.length, 'new flag')}`}>
            {list(result.fresh)}
          </Group>
        )}
        {result.replaced.length > 0 && (
          <Group
            icon={<TriangleAlert size={14} className="text-warning" aria-hidden />}
            title={`Updated ${plural(result.replaced.length, 'existing flag')}`}
          >
            {list(result.replaced)}
          </Group>
        )}
        {result.failed.length > 0 && (
          <Group icon={<X size={14} className="text-danger" aria-hidden />} title={`${plural(result.failed.length, 'copy', 'copies')} failed`}>
            {result.failed.map(({ key, team, reason }, index) => (
              <li key={index}>
                <code>{key}</code> <span className="text-muted">{team !== null && `→ ${nameOf(team)} `}– {reason}</span>
              </li>
            ))}
          </Group>
        )}
        {result.warnings.length > 0 && (
          <Banner tone="warning">
            {result.warnings.map((warning) => (
              <p key={warning}>{warning}</p>
            ))}
          </Banner>
        )}
      </AskDialog>
    )
  }
  return (
    <AskDialog
      open
      onClose={close}
      title={title}
      error={copy.error}
      actions={
        <>
          <Button disabled={copy.isPending} onClick={close}>
            Cancel
          </Button>
          <Button
            variant="primary"
            loading={copy.isPending}
            disabledReason={targets.length === 0 ? 'Select at least one project' : undefined}
            onClick={() => copy.mutate()}
          >
            {copy.isPending ? `Copying ${done + 1} of ${flags.length}…` : 'Copy flags'}
          </Button>
        </>
      }
    >
      <Banner tone="warning">
        <ul className="list-disc pl-4">
          <li>If a flag with the same key exists in a destination, it will be overwritten.</li>
          <li>A cohort that a flag uses must exist in the destination with the same name.</li>
        </ul>
      </Banner>
      <Field label="Destination projects">
        <MultiCombobox
          aria-label="Destination projects"
          placeholder="Select projects to copy to"
          options={others}
          values={targets}
          onChange={setTargets}
          disabled={copy.isPending}
        />
      </Field>
      <Checkbox label="Copy pending scheduled changes" checked={withSchedule} onChange={setWithSchedule} disabled={copy.isPending} />
      <Checkbox label="Copy as disabled" hint="Enable the copies there when you are ready." checked={off} onChange={setOff} disabled={copy.isPending} />
    </AskDialog>
  )
}
