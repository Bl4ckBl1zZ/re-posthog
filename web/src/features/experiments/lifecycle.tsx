import { useNavigate } from '@tanstack/react-router'
import { Archive, ArchiveRestore, CircleStop, Copy, Ellipsis, Pause, Play, RotateCcw, Snowflake, Trash2, Trophy } from 'lucide-react'
import { useState } from 'react'

import type { UseMutationResult } from '@tanstack/react-query'

import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { Select } from '@/components/select'
import { Checkbox } from '@/components/switch'

import { type Action, type Conclusion, type Experiment, variantsOf } from './api'
import { CONCLUSIONS, toKey } from './status'

type Open = 'launch' | 'pause' | 'freeze' | 'end' | 'ship' | 'archive' | 'reset' | 'duplicate' | 'delete' | null

interface LifecycleProps {
  experiment: Experiment
  act: UseMutationResult<Experiment, Error, Action>
  remove: UseMutationResult<unknown, Error, void>
}

/** The buttons that move an experiment on, each with a question before it. */
export function Lifecycle({ experiment, act, remove }: LifecycleProps) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const [open, setOpen] = useState<Open>(null)
  const { status, archived, feature_flag: flag } = experiment
  const show = (next: Open) => {
    act.reset()
    remove.reset()
    setOpen(next)
  }
  const close = (isOpen: boolean) => !isOpen && setOpen(null)
  const run = (action: Action) => act.mutate(action, { onSuccess: () => setOpen(null) })
  const isRunning = status === 'running' || status === 'exposure_frozen'
  const isLive = isRunning || status === 'paused'
  const question = { onOpenChange: close, pending: act.isPending, error: act.error }
  return (
    <>
      {status === 'draft' && (
        <Button variant="primary" icon={<Play size={14} aria-hidden />} onClick={() => show('launch')}>
          Launch
        </Button>
      )}
      {isRunning && (
        <Button icon={<Pause size={14} aria-hidden />} onClick={() => show('pause')}>
          Pause
        </Button>
      )}
      {status === 'paused' && (
        <Button icon={<Play size={14} aria-hidden />} loading={act.isPending} onClick={() => run({ action: 'resume' })}>
          Resume
        </Button>
      )}
      {isLive && (
        <Button icon={<CircleStop size={14} aria-hidden />} onClick={() => show('end')}>
          End
        </Button>
      )}
      {status !== 'draft' && !archived && (
        <Button variant="primary" icon={<Trophy size={14} aria-hidden />} onClick={() => show('ship')}>
          Ship a variant
        </Button>
      )}
      <Menu align="end" trigger={<IconButton label="More actions" icon={<Ellipsis size={16} aria-hidden />} />}>
        <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={() => show('duplicate')}>
          Duplicate
        </MenuItem>
        {experiment.can_freeze_exposure && (
          <MenuItem icon={<Snowflake size={14} aria-hidden />} onSelect={() => show('freeze')}>
            Let nobody new in
          </MenuItem>
        )}
        {status === 'exposure_frozen' && (
          <MenuItem icon={<Snowflake size={14} aria-hidden />} onSelect={() => run({ action: 'unfreeze_exposure' })}>
            Let new people in
          </MenuItem>
        )}
        {status !== 'draft' && (
          <MenuItem icon={<RotateCcw size={14} aria-hidden />} onSelect={() => show('reset')}>
            Reset to draft
          </MenuItem>
        )}
        {status === 'stopped' && !archived && (
          <MenuItem icon={<Archive size={14} aria-hidden />} onSelect={() => show('archive')}>
            Archive
          </MenuItem>
        )}
        {archived && (
          <MenuItem icon={<ArchiveRestore size={14} aria-hidden />} onSelect={() => run({ action: 'unarchive' })}>
            Unarchive
          </MenuItem>
        )}
        <MenuSeparator />
        <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => show('delete')}>
          Delete
        </MenuItem>
      </Menu>

      <ConfirmDialog
        {...question}
        open={open === 'launch'}
        title="Launch this experiment?"
        confirmLabel="Launch experiment"
        onConfirm={() => run({ action: 'launch' })}
      >
        The flag <code>{flag.key}</code> is enabled, and people get their variants from now on.
      </ConfirmDialog>
      <ConfirmDialog
        {...question}
        open={open === 'pause'}
        title="Pause this experiment?"
        confirmLabel="Pause experiment"
        onConfirm={() => run({ action: 'pause' })}
      >
        The flag <code>{flag.key}</code> is disabled, so nobody gets a variant until you resume. Results stay.
      </ConfirmDialog>
      <ConfirmDialog
        {...question}
        open={open === 'freeze'}
        title="Let nobody new in?"
        confirmLabel="Freeze experiment"
        onConfirm={() => run({ action: 'freeze_exposure' })}
      >
        People who take part keep their variants, and what they do still counts. Nobody else gets one. Use this to see what
        a change does over a longer time.
      </ConfirmDialog>
      <ConfirmDialog
        {...question}
        open={open === 'reset'}
        title="Reset to a draft?"
        confirmLabel="Reset experiment"
        onConfirm={() => run({ action: 'reset' })}
      >
        Its dates and its conclusion are lost, and results start again with the next launch. The flag stays as it is.
      </ConfirmDialog>
      <ConfirmDialog
        open={open === 'delete'}
        onOpenChange={close}
        pending={remove.isPending}
        error={remove.error}
        title="Delete this experiment?"
        confirmLabel="Delete experiment"
        onConfirm={() =>
          remove.mutate(undefined, {
            onSuccess: () => void navigate({ to: '/project/$teamId/experiments', params: { teamId } }),
          })
        }
      >
        Its settings and results are gone. The flag <code>{flag.key}</code> stays, and keeps giving people their variants.
      </ConfirmDialog>

      <Dialog
        open={open === 'end'}
        onOpenChange={close}
        title="End this experiment"
        description="Later events do not count any more. The flag stays as it is, so people keep their variants."
      >
        <EndForm experiment={experiment} act={act} onCancel={() => setOpen(null)} onSubmit={run} />
      </Dialog>
      <Dialog
        open={open === 'ship'}
        onOpenChange={close}
        title="Ship a variant"
        description={isLive ? 'One variant for everybody. This ends the experiment.' : 'One variant for everybody.'}
      >
        <EndForm ship experiment={experiment} act={act} onCancel={() => setOpen(null)} onSubmit={run} />
      </Dialog>
      <Dialog open={open === 'archive'} onOpenChange={close} title="Archive this experiment" description="It moves to the archive, where you can bring it back.">
        <ArchiveForm experiment={experiment} act={act} onCancel={() => setOpen(null)} onSubmit={run} />
      </Dialog>
      <Dialog open={open === 'duplicate'} onOpenChange={close} title="Duplicate this experiment" description="The copy is a draft with the same variants and metrics.">
        <Form<{ name: string; feature_flag_key: string }>
          error={act.error}
          onSubmit={(body) =>
            act.mutate(
              { action: 'duplicate', body },
              {
                onSuccess: ({ id }) => {
                  setOpen(null)
                  void navigate({
                    to: '/project/$teamId/experiments/$experimentId',
                    params: { teamId, experimentId: String(id) },
                  })
                },
              },
            )
          }
        >
          <TextField label="Name" name="name" required defaultValue={`${experiment.name} (Copy)`} />
          <TextField
            mono
            label="Key of the feature flag"
            name="feature_flag_key"
            required
            defaultValue={toKey(`${flag.key} copy`)}
            hint="With the key of an existing flag, both experiments change the same flag."
          />
          <DialogActions>
            <Button onClick={() => setOpen(null)}>Cancel</Button>
            <Button type="submit" variant="primary" loading={act.isPending}>
              Duplicate
            </Button>
          </DialogActions>
        </Form>
      </Dialog>
    </>
  )
}

interface ActionFormProps {
  experiment: Experiment
  act: LifecycleProps['act']
  onCancel: () => void
  onSubmit: (action: Action) => void
}

function EndForm({ experiment, act, onCancel, onSubmit, ship = false }: ActionFormProps & { ship?: boolean }) {
  const variants = variantsOf(experiment)
  const [variant, setVariant] = useState(variants[1]?.key ?? variants[0]?.key ?? '')
  const [everyone, setEveryone] = useState(false)
  const [conclusion, setConclusion] = useState<Conclusion | 'none'>(experiment.conclusion ?? 'none')
  return (
    <Form<{ comment: string }>
      error={act.error}
      onSubmit={({ comment }) => {
        const body = { conclusion: conclusion === 'none' ? null : conclusion, conclusion_comment: comment }
        onSubmit(
          ship
            ? { action: 'ship_variant', body: { ...body, variant_key: variant, release_to_everyone: everyone } }
            : { action: 'end', body },
        )
      }}
    >
      {ship && (
        <>
          <Field label="Variant">
            <Select options={variants.map(({ key }) => ({ value: key, label: key }))} value={variant} onChange={setVariant} />
          </Field>
          <Checkbox
            label="Also for people who do not meet the conditions of the flag"
            hint="Without this, only people who took part in the experiment get it."
            checked={everyone}
            onChange={setEveryone}
          />
        </>
      )}
      <Field label="Conclusion">
        <Select options={[{ value: 'none', label: 'None' }, ...CONCLUSIONS]} value={conclusion} onChange={setConclusion} />
      </Field>
      <Field label="Comment" name="comment">
        <TextArea rows={3} defaultValue={experiment.conclusion_comment ?? ''} />
      </Field>
      <DialogActions>
        <Button onClick={onCancel}>Cancel</Button>
        <Button type="submit" variant="primary" loading={act.isPending}>
          {ship ? 'Ship variant' : 'End experiment'}
        </Button>
      </DialogActions>
    </Form>
  )
}

function ArchiveForm({ experiment, act, onCancel, onSubmit }: ActionFormProps) {
  const [disable, setDisable] = useState(false)
  return (
    <Form error={act.error} onSubmit={() => onSubmit({ action: 'archive', body: { disable_feature_flag: disable } })}>
      {experiment.feature_flag.active && (
        <Checkbox
          label={`Disable and archive the flag ${experiment.feature_flag.key} too`}
          hint="People who get a variant from it stop getting one."
          checked={disable}
          onChange={setDisable}
        />
      )}
      <DialogActions>
        <Button onClick={onCancel}>Cancel</Button>
        <Button type="submit" variant="primary" loading={act.isPending}>
          Archive
        </Button>
      </DialogActions>
    </Form>
  )
}
