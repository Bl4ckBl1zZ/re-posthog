import { useQuery } from '@tanstack/react-query'
import { ImagePlus, X } from 'lucide-react'
import { type ReactNode, useId, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Dialog } from '@/components/dialog'
import { Field, TextArea } from '@/components/field'
import { Panel } from '@/components/page'
import { Select } from '@/components/select'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { DataTable } from '@/components/table'
import { toast } from '@/components/toast'
import { MOST_BYTES, PICTURE_TYPES, uploadPicture } from '@/features/dashboards/api'
import { type FeatureFlag, useFlag } from '@/features/flags/api'
import { AskDialog } from '@/features/flags/ask-dialog'
import { ConditionsEditor, useAudience } from '@/features/flags/conditions'
import { useFlagChange } from '@/features/flags/flag-actions'
import { findProblems, summarizeCondition, toChange, toForm } from '@/features/flags/model'

import { baselineOf, type Experiment, holdoutsQuery, type Parameters, type Variant, variantsOf } from './api'
import { useChange, useChanged } from './experiment-actions'
import { DistributionEditor, variantsProblem } from './variants-editor'

/** Who gets the experiment, and how they are divided. */
export function VariantsTab({ experiment }: { experiment: Experiment }) {
  return (
    <div className="flex flex-col gap-6">
      <ReleaseConditions experiment={experiment} />
      <Distribution experiment={experiment} />
    </div>
  )
}

function ReleaseConditions({ experiment }: { experiment: Experiment }) {
  const teamId = useTeamId()
  const flag = useFlag(teamId, experiment.feature_flag.id)
  const [isEditing, setEditing] = useState(false)
  const groupType = experiment.feature_flag.filters.aggregation_group_type_index ?? null
  const audience = useAudience(teamId, groupType)
  const { groups } = experiment.feature_flag.filters
  return (
    <Panel
      flush
      title="Release conditions"
      description="Who can enter the experiment. The first condition set that fits decides."
      actions={
        <Button
          disabledReason={flag.data && !flag.data.can_edit ? 'You may not edit this flag.' : flag.data ? undefined : 'The flag is still loading'}
          onClick={() => setEditing(true)}
        >
          Manage release conditions
        </Button>
      }
    >
      <DataTable
        label="Release conditions"
        rows={groups.map((group, index) => ({ group, index }))}
        rowKey={({ index }) => index}
        empty={<p className="px-4 py-6 text-muted">There are no condition sets, so nobody enters the experiment.</p>}
        columns={[
          {
            id: 'set',
            header: 'Condition set',
            cell: ({ group, index }) => (
              <span>
                <span className="font-medium">Set {index + 1}</span>{' '}
                <span className="text-muted">{summarizeCondition({ ...group, properties: group.properties ?? [] }, audience)}</span>
              </span>
            ),
          },
          { id: 'rollout', header: 'Rollout', align: 'right', cell: ({ group }) => `${group.rollout_percentage ?? 100}%` },
          { id: 'override', header: 'Override', cell: ({ group }) => (group.variant ? <span className="font-mono text-xs">{group.variant}</span> : '--') },
        ]}
      />
      {isEditing && flag.data && <ConditionsDialog experiment={experiment} flag={flag.data} onClose={() => setEditing(false)} />}
    </Panel>
  )
}

function ConditionsDialog({ experiment, flag, onClose }: { experiment: Experiment; flag: FeatureFlag; onClose: () => void }) {
  const teamId = useTeamId()
  const changed = useChanged()
  const [form, setForm] = useState(() => toForm(flag))
  const change = useFlagChange()
  const problems = findProblems(form).conditions
  const hasProblem = Object.keys(problems).length > 0
  const isRunning = experiment.status === 'running'
  const save = () =>
    change.mutate(
      { id: flag.id, change: toChange(form, flag) },
      {
        onSuccess: async ({ filters }) => {
          await changed({
            ...experiment,
            feature_flag: { ...experiment.feature_flag, filters: { ...experiment.feature_flag.filters, groups: filters?.groups ?? [] } },
          })
          toast.success('Release conditions saved')
          onClose()
        },
      },
    )
  return (
    <AskDialog
      open
      size="lg"
      onClose={onClose}
      title="Manage release conditions"
      error={change.error}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={change.isPending} disabledReason={hasProblem ? 'A condition set is not finished' : undefined} onClick={save}>
            Save
          </Button>
        </>
      }
    >
      {isRunning && (
        <Banner tone="warning">
          The experiment is running. Another audience can make the groups differ, which makes its results less reliable.
        </Banner>
      )}
      <ConditionsEditor
        teamId={teamId}
        conditions={form.conditions}
        onChange={(conditions) => setForm({ ...form, conditions })}
        groupType={form.groupType}
        variants={variantsOf(experiment).map(({ key }) => key)}
        problems={problems}
      />
    </AskDialog>
  )
}

/** The part of all people who enter that gets this variant, once the holdout is out. */
const shareOf = ({ rollout_percentage: share }: Variant, { holdout }: Experiment) => Number(((share * (100 - (holdout?.filters[0]?.rollout_percentage ?? 0))) / 100).toFixed(2))

function Distribution({ experiment }: { experiment: Experiment }) {
  const [isEditing, setEditing] = useState(false)
  const change = useChange(experiment)
  const variants = variantsOf(experiment)
  const baseline = baselineOf(experiment)
  const { holdout, excluded_variants: excluded, parameters } = experiment
  const tests = variants.filter(({ key }) => key !== baseline && !excluded.includes(key))
  const isLast = (key: string) => tests.length === 1 && tests[0]?.key === key
  return (
    <Panel
      flush
      title="Distribution"
      description={holdout ? `The holdout “${holdout.name}” keeps ${holdout.filters[0]?.rollout_percentage ?? 0}% of the people out.` : 'How the people who enter are divided.'}
      actions={
        <Button disabledReason={experiment.end_date === null ? undefined : 'The experiment is over'} onClick={() => setEditing(true)}>
          Manage distribution
        </Button>
      }
    >
      <DataTable
        label="Distribution"
        rows={variants}
        rowKey={({ key }) => key}
        columns={[
          {
            id: 'variant',
            header: 'Variant',
            cell: ({ key, name }) => (
              <span className="flex flex-col">
                <span className="font-mono text-xs font-medium wrap-anywhere">{key}</span>
                {name && <span className="text-xs text-muted">{name}</span>}
              </span>
            ),
          },
          { id: 'split', header: 'Split', align: 'right', cell: (variant) => `${shareOf(variant, experiment)}%` },
          {
            id: 'included',
            header: 'Include in analysis',
            cell: ({ key }) =>
              key === baseline ? (
                <Badge>Baseline</Badge>
              ) : (
                <Switch
                  label={excluded.includes(key) ? 'Excluded' : 'Included'}
                  {...(isLast(key) && { hint: 'At least one test variant must remain in analysis' })}
                  checked={!excluded.includes(key)}
                  disabled={isLast(key) || change.isPending}
                  onChange={(isIn) =>
                    change.mutate(
                      { excluded_variants: isIn ? excluded.filter((one) => one !== key) : [...excluded, key] },
                      { onError: (error) => toast.error('The variant was not changed', error.message) },
                    )
                  }
                />
              ),
          },
          { id: 'pictures', header: 'Screenshot', belowOnPhone: true, cell: ({ key }) => <Pictures experiment={experiment} variant={key} /> },
          { id: 'notes', header: 'Notes', belowOnPhone: true, cell: ({ key }) => <Notes key={parameters.variant_notes?.[key]} experiment={experiment} variant={key} /> },
        ]}
      />
      {isEditing && <DistributionDialog experiment={experiment} onClose={() => setEditing(false)} />}
    </Panel>
  )
}

const NONE = 'none'

function DistributionDialog({ experiment, onClose }: { experiment: Experiment; onClose: () => void }) {
  const teamId = useTeamId()
  const isDraft = experiment.status === 'draft'
  const holdouts = useQuery({ ...holdoutsQuery(teamId), enabled: isDraft })
  const [variants, setVariants] = useState(() => variantsOf(experiment))
  const [rollout, setRollout] = useState(experiment.feature_flag.filters.groups[0]?.rollout_percentage ?? 100)
  const [holdout, setHoldout] = useState(experiment.holdout_id)
  const change = useChange(experiment)
  const problem = variantsProblem(variants) ?? (rollout >= 0 && rollout <= 100 ? undefined : 'A share is between 0 and 100%.')
  const save = () =>
    change.mutate(
      {
        feature_flag: { filters: { multivariate: { variants }, groups: [{ rollout_percentage: rollout }] } },
        ...(!isDraft && { update_feature_flag_params: true }),
        ...(holdout !== experiment.holdout_id && { holdout_id: holdout }),
      },
      {
        onSuccess: () => {
          toast.success('Distribution saved')
          onClose()
        },
      },
    )
  return (
    <AskDialog
      open
      size="lg"
      onClose={onClose}
      title="Change experiment distribution"
      error={change.error}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={change.isPending} disabledReason={problem} onClick={save}>
            Save distribution
          </Button>
        </>
      }
    >
      {!isDraft && (
        <Banner tone="warning">
          The experiment has started. Another distribution moves some people to another variant, who then count as having seen several. Their
          number is in the exposures.
        </Banner>
      )}
      <DistributionEditor variants={variants} onChange={setVariants} rollout={rollout} onRollout={setRollout} canEditKeys={isDraft} />
      {isDraft && (
        <Field label="Holdout group" hint="People who are kept out of this and other experiments. It cannot be changed after the launch.">
          <Select
            options={[
              { value: NONE, label: 'No holdout' },
              ...(holdouts.data?.results ?? []).map(({ id, name, filters }) => ({ value: String(id), label: `${name} (${filters[0]?.rollout_percentage ?? 0}%)` })),
            ]}
            value={holdout === null ? NONE : String(holdout)}
            onChange={(value) => setHoldout(value === NONE ? null : Number(value))}
          />
        </Field>
      )}
    </AskDialog>
  )
}

function Notes({ experiment, variant }: { experiment: Experiment; variant: string }) {
  const saved = experiment.parameters.variant_notes?.[variant] ?? ''
  const [text, setText] = useState(saved)
  const change = useChange(experiment)
  const save = () => {
    if (text === saved) return
    change.mutate(
      { parameters: { ...experiment.parameters, variant_notes: { ...experiment.parameters.variant_notes, [variant]: text } } },
      { onError: (error) => toast.error('The note was not saved', error.message) },
    )
  }
  return (
    <span className="block min-w-48">
      <TextArea rows={2} aria-label={`Notes on ${variant}`} placeholder="Add a note" value={text} onChange={(event) => setText(event.target.value)} onBlur={save} />
    </span>
  )
}

const MOST = 5
const pictureUrl = (id: string) => `/uploaded_media/${encodeURIComponent(id)}`

export function picturesOf({ variant_screenshot_media_ids: all }: Parameters, variant: string): string[] {
  const found = all?.[variant]
  return found === undefined ? [] : Array.isArray(found) ? found : [found]
}

const toBase64 = (file: File) =>
  new Promise<string>((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result).replace(/^[^,]*,/, ''))
    reader.onerror = () => reject(new Error('This file could not be read.'))
    reader.readAsDataURL(file)
  })

/** How the variant looks. */
function Pictures({ experiment, variant }: { experiment: Experiment; variant: string }): ReactNode {
  const teamId = useTeamId()
  const inputId = useId()
  const change = useChange(experiment)
  const [shown, setShown] = useState<string | null>(null)
  const ids = picturesOf(experiment.parameters, variant)
  const save = (next: string[]) =>
    change.mutateAsync({
      parameters: { ...experiment.parameters, variant_screenshot_media_ids: { ...experiment.parameters.variant_screenshot_media_ids, [variant]: next } },
    })
  const add = useMutation({
    mutationFn: async (file: File) => {
      if (!PICTURE_TYPES.includes(file.type)) throw new Error('Choose a PNG, JPEG, GIF or WebP picture.')
      if (file.size > MOST_BYTES) throw new Error('A picture can have 4 MB at most.')
      const { id } = await uploadPicture(teamId, file.name, await toBase64(file))
      await save([...ids, id])
    },
    onError: (error) => toast.error('The screenshot was not added', error.message),
  })
  const isBusy = add.isPending || change.isPending
  return (
    <span className="flex flex-wrap items-center gap-1.5">
      {ids.map((id, index) => (
        <span key={id} className="group/picture relative">
          <button type="button" aria-label={`Show screenshot ${index + 1} of ${variant}`} onClick={() => setShown(id)} className="block rounded-sm border border-line">
            <img src={pictureUrl(id)} alt="" loading="lazy" className="h-12 w-16 rounded-sm object-cover" />
          </button>
          <span className="absolute -top-2 -right-2 rounded-full bg-surface opacity-0 group-hover/picture:opacity-100 focus-within:opacity-100 pointer-coarse:opacity-100">
            <IconButton
              size="sm"
              label={`Remove screenshot ${index + 1} of ${variant}`}
              disabled={isBusy}
              icon={<X size={12} aria-hidden />}
              onClick={() => void save(ids.filter((one) => one !== id)).catch((error: Error) => toast.error('The screenshot was not removed', error.message))}
            />
          </span>
        </span>
      ))}
      {ids.length < MOST && (
        <label
          htmlFor={inputId}
          aria-busy={isBusy}
          className="inline-flex h-12 w-16 cursor-pointer items-center justify-center rounded-sm border border-dashed border-control text-muted focus-within:outline-2 focus-within:outline-accent hover:border-muted hover:text-text"
        >
          <ImagePlus size={16} aria-hidden />
          <input
            id={inputId}
            type="file"
            aria-label={`Add a screenshot of ${variant}`}
            accept={PICTURE_TYPES.join(',')}
            disabled={isBusy}
            className="sr-only"
            onChange={(event) => {
              const file = event.target.files?.[0]
              // So that the same file can be chosen again.
              event.target.value = ''
              if (file) add.mutate(file)
            }}
          />
        </label>
      )}
      <Dialog open={shown !== null} size="lg" onOpenChange={(open) => !open && setShown(null)} title={`Screenshot of ${variant}`}>
        {shown !== null && <img src={pictureUrl(shown)} alt={`How ${variant} looks`} className="mx-auto max-h-[70vh] max-w-full" />}
      </Dialog>
    </span>
  )
}

/** For parts of the page that need all of the flag. */
export function WithFlag({ experiment, children }: { experiment: Experiment; children: (flag: FeatureFlag) => ReactNode }) {
  const flag = useFlag(useTeamId(), experiment.feature_flag.id)
  if (flag.data) return children(flag.data)
  if (flag.error) return <ErrorState title="The flag could not be loaded" error={flag.error} onRetry={() => void flag.refetch()} />
  return <LoadingState />
}
