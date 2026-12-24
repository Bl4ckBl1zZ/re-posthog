import { useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import {
  Archive,
  ArchiveRestore,
  ChartLine,
  ClipboardList,
  Copy,
  CopyPlus,
  Eye,
  Pencil,
  ToggleLeft,
  ToggleRight,
  Trash2,
  Undo2,
} from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { AppLink } from '@/components/app-link'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import type { MenuEntry } from '@/components/menu'
import { LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { copyText } from '@/lib/clipboard'

import { type DependentFlag, type FeatureFlag, type FlagChange, flagsKey, updateFlag, useDependentFlags } from './api'
import { AskDialog } from './ask-dialog'
import { insightOfFlag, surveyOfFlag } from './links'
import { describeRollout } from './model'

/** Changes a flag and brings all lists and pages that show it up to date. */
export function useFlagChange() {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({ id, change }: { id: number; change: FlagChange }) => updateFlag(teamId, id, change),
    onSettled: () => queryClient.invalidateQueries({ queryKey: flagsKey(teamId) }),
  })
}

export const copyKey = (key: string) =>
  void copyText(key).then(
    () => toast.success('Key copied'),
    () => toast.error('The key could not be copied'),
  )

export interface Blocker {
  kind: string
  name: string
  href: string
}

/** What must go before the flag can be deleted. */
export function findBlockers(teamId: number, flag: FeatureFlag, dependents: readonly DependentFlag[]): Blocker[] {
  const at = (path: string) => `/project/${teamId}/${path}`
  return [
    ...flag.features.map(({ id, name }) => ({ kind: 'Early access feature', name, href: at(`early_access_features/${id}`) })),
    ...flag.experiment_set_metadata
      .filter(({ running }) => running)
      .map(({ id, name }) => ({ kind: 'Running experiment', name, href: at(`experiments/${id}`) })),
    ...(flag.surveys ?? []).map(({ id, name }) => ({ kind: 'Survey', name, href: at(`surveys/${id}`) })),
    ...dependents.map(({ id, key }) => ({ kind: 'Feature flag', name: key, href: at(`feature_flags/${id}`) })),
  ]
}

type Asking = { what: 'state' | 'archive' | 'delete'; flag: FeatureFlag }

interface Options {
  onDeleted?: () => void
}

/**
 * What can be done with a flag, for the menu of a row and for the panel of its page. `dialogs` must be on the
 * page once.
 */
export function useFlagActions({ onDeleted }: Options = {}) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const change = useFlagChange()
  const [asking, setAsking] = useState<Asking | null>(null)
  const ask = (what: Asking['what'], flag: FeatureFlag) => {
    change.reset()
    setAsking({ what, flag })
  }
  const close = () => setAsking(null)
  const quick = (flag: FeatureFlag, next: FlagChange, done: string) =>
    change.mutate(
      { id: flag.id, change: next },
      { onSuccess: () => toast.success(done), onError: (error) => toast.error('That did not work', error.message) },
    )
  const restore = (flag: FeatureFlag) => quick(flag, { deleted: false }, 'Flag restored')
  const unarchive = (flag: FeatureFlag) => quick(flag, { archived: false }, 'Flag is back in the list')
  const duplicate = (flag: FeatureFlag) =>
    void navigate({ to: '/project/$teamId/feature_flags/new', params: { teamId }, search: { from: flag.id } })

  const lacksRight = (flag: FeatureFlag) => (flag.can_edit ? undefined : 'You may not edit this flag.')
  const menu = (flag: FeatureFlag): MenuEntry[] => {
    const params = { teamId, flagId: String(flag.id) }
    const view: MenuEntry = {
      label: 'View',
      icon: <Eye size={14} aria-hidden />,
      link: { to: '/project/$teamId/feature_flags/$flagId', params, search: {} },
    }
    const copy: MenuEntry = { label: 'Copy key', icon: <Copy size={14} aria-hidden />, onSelect: () => copyKey(flag.key) }
    const disabledReason = lacksRight(flag)
    if (flag.deleted) {
      return [view, copy, { label: 'Restore', separator: true, icon: <Undo2 size={14} aria-hidden />, disabledReason, onSelect: () => restore(flag) }]
    }
    return [
      view,
      copy,
      {
        label: 'Edit',
        icon: <Pencil size={14} aria-hidden />,
        disabledReason,
        link: { to: '/project/$teamId/feature_flags/$flagId/edit', params },
      },
      { label: 'Duplicate', icon: <CopyPlus size={14} aria-hidden />, onSelect: () => duplicate(flag) },
      { label: 'Try out in Insights', icon: <ChartLine size={14} aria-hidden />, href: insightOfFlag(teamId, flag.key) },
      { label: 'Create survey', icon: <ClipboardList size={14} aria-hidden />, href: surveyOfFlag(teamId, flag.id) },
      !flag.archived && {
        label: flag.active ? 'Disable' : 'Enable',
        separator: true,
        icon: flag.active ? <ToggleLeft size={14} aria-hidden /> : <ToggleRight size={14} aria-hidden />,
        disabledReason,
        onSelect: () => ask('state', flag),
      },
      flag.archived
        ? { label: 'Unarchive', separator: true, icon: <ArchiveRestore size={14} aria-hidden />, disabledReason, onSelect: () => unarchive(flag) }
        : { label: 'Archive', icon: <Archive size={14} aria-hidden />, disabledReason, onSelect: () => ask('archive', flag) },
      { label: 'Delete', danger: true, icon: <Trash2 size={14} aria-hidden />, disabledReason, onSelect: () => ask('delete', flag) },
    ]
  }

  const { what, flag } = asking ?? {}
  const save = (next: FlagChange, done: string) => {
    if (!flag) return
    change.mutate(
      { id: flag.id, change: next },
      {
        onSuccess: () => {
          close()
          toast.success(done)
        },
      },
    )
  }
  const dialogs = flag && (
    <>
      <StateDialog open={what === 'state'} flag={flag} onClose={close} change={change} save={save} />
      <AskDialog
        open={what === 'archive'}
        onClose={close}
        title="Archive this flag?"
        error={change.error}
        actions={
          <>
            <Button onClick={close}>Cancel</Button>
            <Button
              variant="primary"
              loading={change.isPending}
              onClick={() => save({ archived: true, ...(flag.active && { active: false }) }, 'Flag archived')}
            >
              {flag.active ? 'Disable and archive' : 'Archive'}
            </Button>
          </>
        }
      >
        <p>
          {flag.active && 'It is turned off, so nobody gets it any more. '}
          Archived flags are hidden from the list. Linked experiments and surveys keep their data, and you can bring the flag
          back at any time.
        </p>
      </AskDialog>
      {what === 'delete' && (
        <DeleteDialog
          flag={flag}
          onClose={close}
          pending={change.isPending}
          error={change.error}
          onConfirm={() =>
            change.mutate(
              { id: flag.id, change: { deleted: true } },
              {
                onSuccess: () => {
                  close()
                  const undo = () => change.mutateAsync({ id: flag.id, change: { deleted: false } })
                  toast.undo(`${flag.key} deleted`, undo)
                  onDeleted?.()
                },
              },
            )
          }
        />
      )}
    </>
  )
  return { menu, ask, restore, unarchive, duplicate, dialogs, isPending: change.isPending }
}

interface StateDialogProps {
  open: boolean
  flag: FeatureFlag
  onClose: () => void
  change: { isPending: boolean; error: Error | null }
  save: (change: FlagChange, done: string) => void
}

/** Turning a flag off or on reaches everybody at once, so it is asked for first. */
function StateDialog({ open, flag, onClose, change, save }: StateDialogProps) {
  const cancel = <Button onClick={onClose}>Cancel</Button>
  if (flag.active) {
    return (
      <AskDialog
        open={open}
        onClose={onClose}
        title="Disable this flag?"
        error={change.error}
        actions={
          <>
            {cancel}
            <Button variant="danger" disabled={change.isPending} onClick={() => save({ active: false, archived: true }, `${flag.key} is disabled and archived`)}>
              Disable and archive
            </Button>
            <Button variant="primary" loading={change.isPending} onClick={() => save({ active: false }, `${flag.key} is disabled`)}>
              Disable only
            </Button>
          </>
        }
      >
        <p>
          <code>{flag.key}</code> is rolled back at once for everybody that its release conditions fit. Done with it for good?
          Archive it too: archived flags are hidden from the list, and linked experiments and surveys keep their data.
        </p>
      </AskDialog>
    )
  }
  return (
    <AskDialog
      open={open}
      onClose={onClose}
      title="Enable this flag?"
      error={change.error}
      actions={
        <>
          {cancel}
          <Button variant="primary" loading={change.isPending} onClick={() => save({ active: true }, `${flag.key} is enabled`)}>
            Enable
          </Button>
        </>
      }
    >
      <p>
        <code>{flag.key}</code> is released at once to: {describeRollout(flag)}.
      </p>
    </AskDialog>
  )
}

interface DeleteDialogProps {
  flag: FeatureFlag
  onClose: () => void
  onConfirm: () => void
  pending: boolean
  error: Error | null
}

function DeleteDialog({ flag, onClose, onConfirm, pending, error }: DeleteDialogProps) {
  const teamId = useTeamId()
  const dependents = useDependentFlags(teamId, flag.id)
  if (dependents.isPending) {
    return (
      <AskDialog open onClose={onClose} title="Delete feature flag?" actions={<Button onClick={onClose}>Cancel</Button>}>
        <LoadingState label="Looking for what uses it…" />
      </AskDialog>
    )
  }
  // Without the list, the server still refuses when another flag needs this one.
  const blockers = findBlockers(teamId, flag, dependents.data ?? [])
  if (blockers.length > 0) {
    return (
      <AskDialog open onClose={onClose} title="This feature flag can't be deleted yet" actions={<Button onClick={onClose}>Close</Button>}>
        <p>
          <code>{flag.key}</code> is still in use. Unlink or delete the following before deleting this flag:
        </p>
        <ul className="list-disc pl-5">
          {blockers.map(({ kind, name, href }) => (
            <li key={href}>
              {kind}:{' '}
              <AppLink className="text-accent underline" href={href}>
                {name || 'Untitled'}
              </AppLink>
            </li>
          ))}
        </ul>
      </AskDialog>
    )
  }
  return (
    <ConfirmDialog
      open
      onOpenChange={(open) => !open && onClose()}
      title="Delete feature flag?"
      confirmLabel="Delete"
      pending={pending}
      error={error}
      onConfirm={onConfirm}
    >
      Are you sure you want to delete “{flag.key}”? Apps that ask for it get no answer. You can restore it later.
    </ConfirmDialog>
  )
}

/** The state of a flag as a switch, that asks before it does something. */
export function ActiveSwitch({ flag, onAsk, label }: { flag: FeatureFlag; onAsk: () => void; label?: ReactNode }) {
  if (flag.deleted) return <Badge>Deleted</Badge>
  if (flag.archived) return <Badge>Archived</Badge>
  return (
    // Above the link of the row.
    <div className="relative z-1 flex w-fit items-center gap-2">
      <Switch
        label={
          label ?? (
            <>
              {flag.active ? 'Enabled' : 'Disabled'}
              <span className="sr-only">: {flag.key}</span>
            </>
          )
        }
        checked={flag.active}
        disabled={!flag.can_edit}
        onChange={onAsk}
      />
      {flag.status === 'STALE' && <Badge tone="warning">Stale</Badge>}
    </div>
  )
}
