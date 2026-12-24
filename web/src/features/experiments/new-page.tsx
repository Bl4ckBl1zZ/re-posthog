import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { ArrowLeft, ArrowRight, Check, Ellipsis, FlaskConical, Pencil, Trash2 } from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { BackLink } from '@/components/back-link'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Field, Input, TextArea } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import { SceneHeader } from '@/components/scene'
import { Checkbox } from '@/components/switch'
import { toast } from '@/components/toast'
import { type FeatureFlag, useFlagWithKey } from '@/features/flags/api'
import { cx } from '@/lib/cx'
import { useSettled } from '@/lib/use-settled'

import { createExperiment, type ExposureCriteria, type Experiment, experimentQuery, keys, type Metric, type NewExperiment, type Role, sharedMetricsQuery, type Variant } from './api'
import { CriteriaFields, criteriaProblem, readyCriteria } from './exposures'
import { FlagKeyField, unfit } from './flag-key'
import { metricName } from './metric'
import { MetricDialog } from './metric-dialog'
import { MetricTypeBadge } from './metric-type'
import { AddMetric, type Adding } from './metrics-tab'
import { STEPS } from './routes'
import { SharedMetricsDialog } from './shared-metrics-dialog'
import { toKey } from './status'
import { DistributionEditor, VariantsToRead, variantsProblem } from './variants-editor'

const route = getRouteApi('/signed-in/project/$teamId/experiments/new')
type Step = (typeof STEPS)[number]

interface Draft {
  name: string
  hypothesis: string
  /** `null` until somebody types one: it follows the name. */
  key: string | null
  /** Key of the existing flag to use. */
  linked: string | null
  variants: Variant[]
  rollout: number
  persists: boolean
  criteria: ExposureCriteria
  own: Record<Role, Metric[]>
  shared: { id: number; role: Role }[]
}

const EMPTY: Draft = {
  name: '',
  hypothesis: '',
  key: null,
  linked: null,
  variants: [
    { key: 'control', rollout_percentage: 50 },
    { key: 'test', rollout_percentage: 50 },
  ],
  rollout: 100,
  persists: false,
  criteria: { filterTestAccounts: true },
  own: { primary: [], secondary: [] },
  shared: [],
}

const storageKey = (teamId: number) => `new-experiment ${teamId}`

function readDraft(teamId: number): Draft | null {
  try {
    const saved: unknown = JSON.parse(sessionStorage.getItem(storageKey(teamId)) ?? 'null')
    return typeof saved === 'object' && saved !== null ? { ...EMPTY, ...saved } : null
  } catch {
    return null
  }
}
function writeDraft(teamId: number, draft: Draft | null) {
  try {
    if (draft === null) sessionStorage.removeItem(storageKey(teamId))
    else sessionStorage.setItem(storageKey(teamId), JSON.stringify(draft))
  } catch {
    // Without storage, the draft lasts as long as the page.
  }
}

const LABELS: Record<Step, string> = { about: 'Description', variants: 'Variant rollout', analytics: 'Analytics' }

export function NewExperimentPage() {
  const teamId = useTeamId()
  // Each project has a draft of its own.
  return <Wizard key={teamId} teamId={teamId} />
}

/** Three steps to a draft. What is typed stays in this tab, also after a reload. */
function Wizard({ teamId }: { teamId: number }) {
  const { step = 'about', flag: wanted } = route.useSearch()
  const navigate = route.useNavigate()
  const client = useQueryClient()
  const [draft, setDraft] = useState<Draft>(() => {
    const saved = readDraft(teamId)
    if (wanted === undefined) return saved ?? EMPTY
    return saved?.linked === wanted ? saved : { ...EMPTY, linked: wanted }
  })
  const [picked, setPicked] = useState<FeatureFlag | null>(null)
  /** Steps that were left once, or all of them after an attempt to save. */
  const [seen, setSeen] = useState<Step[]>([])
  const edit = (next: Partial<Draft>) => setDraft((before) => ({ ...before, ...next }))
  const isEmpty = JSON.stringify(draft) === JSON.stringify(EMPTY)

  const key = draft.key ?? toKey(draft.name)
  const isPicked = picked !== null && picked.key === draft.linked
  const lookup = useFlagWithKey(teamId, isPicked ? '' : (draft.linked ?? ''))
  const flag = draft.linked === null ? null : isPicked ? picked : (lookup.data ?? null)
  const settled = useSettled(key.trim())
  const taken = useFlagWithKey(teamId, draft.linked === null ? settled : '')

  const create = useMutation({
    mutationFn: (body: NewExperiment) => createExperiment(teamId, body),
    onSuccess: async (made: Experiment) => {
      writeDraft(teamId, null)
      client.setQueryData(experimentQuery(teamId, made.id).queryKey, made)
      void client.invalidateQueries({ queryKey: keys.all(teamId) })
      void client.invalidateQueries({ queryKey: ['flags', teamId] })
      toast.success('Experiment saved as a draft')
      await navigate({ to: '/project/$teamId/experiments/$experimentId', params: { teamId, experimentId: String(made.id) }, search: {} })
    },
  })
  useEffect(() => {
    if (!create.isSuccess) writeDraft(teamId, isEmpty ? null : draft)
  }, [teamId, draft, isEmpty, create.isSuccess])

  const nameProblem = draft.name.trim() === '' ? 'Give the experiment a name' : undefined
  const flagProblem =
    draft.linked !== null
      ? flag
        ? unfit(flag)
        : lookup.isPending
          ? 'The feature flag is still loading'
          : `There is no feature flag “${draft.linked}”`
      : key.trim() === ''
        ? 'Give the feature flag a key'
        : taken.data
          ? 'A feature flag with this key exists already'
          : undefined
  const problems: Record<Step, string | undefined> = {
    about: nameProblem ?? flagProblem,
    variants: draft.linked !== null ? undefined : (variantsProblem(draft.variants) ?? (draft.rollout >= 0 && draft.rollout <= 100 ? undefined : 'A share is between 0 and 100%.')),
    analytics: criteriaProblem(draft.criteria) ?? undefined,
  }
  const at = STEPS.indexOf(step)
  const goTo = (next: Step) => {
    setSeen((before) => [...new Set([...before, step])])
    void navigate({ search: (before) => ({ ...before, step: next === 'about' ? undefined : next }) })
  }
  const save = () => {
    const wrong = STEPS.find((one) => problems[one] !== undefined)
    if (wrong !== undefined) {
      setSeen([...STEPS])
      if (wrong !== step) goTo(wrong)
      return
    }
    create.mutate({
      name: draft.name.trim(),
      description: draft.hypothesis.trim(),
      feature_flag_key: flag?.key ?? key.trim(),
      // An existing flag keeps its variants and conditions.
      ...(flag === null && {
        feature_flag: {
          filters: { multivariate: { variants: draft.variants }, groups: [{ rollout_percentage: draft.rollout }] },
          ensure_experience_continuity: draft.persists,
        },
      }),
      exposure_criteria: readyCriteria(draft.criteria),
      metrics: draft.own.primary,
      metrics_secondary: draft.own.secondary,
      saved_metrics_ids: draft.shared.map(({ id, role }) => ({ id, metadata: { type: role } })),
    })
  }
  const shows = (one: Step) => seen.includes(one)
  const previous = STEPS[at - 1]
  const next = STEPS[at + 1]
  return (
    <>
      <SceneHeader
        name="New experiment"
        icon={<FlaskConical size={16} />}
        back={
          <BackLink to="/project/$teamId/experiments" memoryKey="experiments">
            Experiments
          </BackLink>
        }
        actions={
          !isEmpty && (
            <Button
              onClick={() => {
                setDraft(EMPTY)
                setPicked(null)
                setSeen([])
                void navigate({ search: {} })
              }}
            >
              Start over
            </Button>
          )
        }
      />
      <nav aria-label="Steps" className="pb-5">
        <ol className="flex flex-wrap items-center gap-2">
          {STEPS.map((one, index) => {
            const isWrong = shows(one) && problems[one] !== undefined
            const isDone = shows(one) && !isWrong && one !== step
            return (
              <li key={one} className="flex items-center gap-2">
                {index > 0 && <span aria-hidden className="h-px w-6 bg-line" />}
                <button
                  type="button"
                  aria-current={one === step ? 'step' : undefined}
                  onClick={() => goTo(one)}
                  className={cx('flex items-center gap-2 rounded-md px-2 py-1 hover:bg-raised', one === step ? 'font-semibold' : 'text-muted')}
                >
                  <span
                    aria-hidden
                    className={cx(
                      'flex size-5 items-center justify-center rounded-full text-xs font-semibold',
                      isWrong ? 'bg-danger-soft text-danger' : one === step ? 'bg-solid text-on-solid' : 'bg-sunken',
                    )}
                  >
                    {isWrong ? '!' : isDone ? <Check size={12} /> : index + 1}
                  </span>
                  {LABELS[one]}
                  {isWrong && <span className="sr-only"> (not finished)</span>}
                </button>
              </li>
            )
          })}
        </ol>
      </nav>
      <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_18rem]">
        <div className="flex min-w-0 flex-col gap-6">
          {create.error && <Banner tone="danger">{create.error.message}</Banner>}
          {step === 'about' && (
            <Box title="What are we testing?">
              <Field label="Name" error={shows('about') ? nameProblem : undefined}>
                <Input autoFocus required placeholder="e.g. New checkout flow test" value={draft.name} onValueChange={(name) => edit({ name })} />
              </Field>
              <Field label="Hypothesis" hint="What you change, and what you expect from it.">
                <TextArea
                  rows={4}
                  maxLength={3000}
                  placeholder="We believe that ... will result in ... because ..."
                  value={draft.hypothesis}
                  onChange={(event) => edit({ hypothesis: event.target.value })}
                />
              </Field>
              <FlagKeyField
                teamId={teamId}
                value={key}
                onChange={(text) => edit({ key: text })}
                flag={flag}
                onFlag={(chosen) => {
                  setPicked(chosen)
                  edit({ linked: chosen?.key ?? null })
                }}
                error={shows('about') && draft.linked === null && key.trim() === '' ? flagProblem : undefined}
              />
              {draft.linked !== null && !lookup.isFetching && flagProblem !== undefined && (
                <Banner tone="danger">
                  {flagProblem}.{' '}
                  {flag === null && (
                    <Button size="sm" onClick={() => edit({ linked: null, key: draft.linked })}>
                      Create a new flag with this key
                    </Button>
                  )}
                </Banner>
              )}
            </Box>
          )}
          {step === 'variants' && (
            <Box title="Who sees which variant?">
              {flag ? (
                <>
                  <Banner>
                    For linked feature flags, this step is read-only. You can change the variants and the rollout on the page of the{' '}
                    <Link className="text-accent underline" to="/project/$teamId/feature_flags/$flagId" params={{ teamId, flagId: String(flag.id) }} search={{}}>
                      feature flag
                    </Link>
                    .
                  </Banner>
                  <VariantsToRead variants={flag.filters?.multivariate?.variants ?? []} rollout={flag.filters?.groups?.[0]?.rollout_percentage ?? 100} />
                </>
              ) : (
                <>
                  <DistributionEditor
                    canEditKeys
                    variants={draft.variants}
                    onChange={(variants) => edit({ variants })}
                    rollout={draft.rollout}
                    onRollout={(rollout) => edit({ rollout })}
                  />
                  <Checkbox
                    label="Persist flag across authentication steps"
                    hint="If your feature flag is evaluated for anonymous users, use this option to ensure the flag value remains consistent after the user logs in."
                    checked={draft.persists}
                    onChange={(persists) => edit({ persists })}
                  />
                </>
              )}
            </Box>
          )}
          {step === 'analytics' && (
            <>
              <Box title="Who is included in the analysis?">
                <CriteriaFields criteria={draft.criteria} onChange={(criteria) => edit({ criteria })} flagKey={flag?.key ?? key} />
                {shows('analytics') && problems.analytics !== undefined && <Banner tone="danger">{problems.analytics}</Banner>}
              </Box>
              <Box title="How to measure impact?">
                <Metrics role="primary" draft={draft} onChange={edit} />
                <Metrics role="secondary" draft={draft} onChange={edit} />
              </Box>
            </>
          )}
          <div className="flex flex-wrap items-center gap-2 border-t border-line pt-4">
            {previous && (
              <Button icon={<ArrowLeft size={14} aria-hidden />} onClick={() => goTo(previous)}>
                Back
              </Button>
            )}
            <span className="flex-1" />
            <Button variant={next ? 'secondary' : 'primary'} loading={create.isPending} onClick={save}>
              Save as draft
            </Button>
            {next && (
              <Button variant="primary" onClick={() => goTo(next)}>
                Continue <ArrowRight size={14} aria-hidden />
              </Button>
            )}
          </div>
        </div>
        <Guide step={step} />
      </div>
    </>
  )
}

function Box({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="flex flex-col gap-4 rounded-lg border border-line bg-surface p-4">
      <h2 className="text-base font-semibold">{title}</h2>
      {children}
    </section>
  )
}

const ABOUT_ROLE = {
  primary: { title: 'Primary metrics', about: 'The main goal of the experiment. They tell whether your hypothesis was right.' },
  secondary: { title: 'Secondary metrics', about: 'More context, and a warning when something else gets worse.' },
}

/** The metrics of a role before there is an experiment. */
function Metrics({ role, draft, onChange }: { role: Role; draft: Draft; onChange: (next: Partial<Draft>) => void }) {
  const teamId = useTeamId()
  const [adding, setAdding] = useState<Adding | null>(null)
  const [editing, setEditing] = useState<number | null>(null)
  const known = useQuery({ ...sharedMetricsQuery(teamId), enabled: draft.shared.length > 0 })
  const own = draft.own[role]
  const shared = draft.shared.filter((one) => one.role === role)
  const setOwn = (metrics: Metric[]) => onChange({ own: { ...draft.own, [role]: metrics } })
  const { title, about } = ABOUT_ROLE[role]
  const close = () => {
    setAdding(null)
    setEditing(null)
  }
  const edited = editing === null ? null : (own[editing] ?? null)
  return (
    <div role="group" aria-label={title} className="flex flex-col gap-2">
      <div className="flex items-start justify-between gap-2">
        <div>
          <h3 className="font-medium">{title}</h3>
          <p className="text-muted">{about}</p>
        </div>
        <AddMetric role={role} onAdd={setAdding} />
      </div>
      {own.length + shared.length > 0 && (
        <ul className="divide-y divide-line rounded-md border border-line">
          {own.map((metric, index) => {
            const name = metricName(metric)
            return (
              <li key={index} className="flex items-center gap-2 px-3 py-2">
                <span className="min-w-0 flex-1 font-medium wrap-anywhere">{name}</span>
                <MetricTypeBadge metric={metric} />
                <IconButton size="sm" label={`Edit ${name}`} icon={<Pencil size={14} aria-hidden />} onClick={() => setEditing(index)} />
                <Menu align="end" trigger={<IconButton size="sm" label={`More for ${name}`} icon={<Ellipsis size={14} aria-hidden />} />}>
                  <MenuItem onSelect={() => setOwn(own.toSpliced(index + 1, 0, { ...metric, name: `${name} (copy)` }))}>Duplicate</MenuItem>
                  <MenuItem danger onSelect={() => setOwn(own.toSpliced(index, 1))}>
                    Delete
                  </MenuItem>
                </Menu>
              </li>
            )
          })}
          {shared.map(({ id }) => {
            const metric = known.data?.results.find((one) => one.id === id)
            const name = metric?.name ?? `Shared metric ${id}`
            return (
              <li key={`shared ${id}`} className="flex items-center gap-2 px-3 py-2">
                <span className="min-w-0 flex-1 font-medium wrap-anywhere">{name}</span>
                <Badge>Shared</Badge>
                {metric && <MetricTypeBadge metric={metric.query} />}
                <IconButton
                  size="sm"
                  label={`Remove ${name}`}
                  icon={<Trash2 size={14} aria-hidden />}
                  onClick={() => onChange({ shared: draft.shared.filter((one) => one.id !== id) })}
                />
              </li>
            )
          })}
        </ul>
      )}
      {(adding?.what === 'new' || edited !== null) && (
        <MetricDialog
          open
          onOpenChange={(open) => !open && close()}
          title={edited === null ? `Create new ${role} metric` : 'Edit metric'}
          metric={edited}
          onSave={(metric) => {
            setOwn(editing === null ? [...own, metric] : own.with(editing, metric))
            close()
          }}
          pending={false}
          error={null}
        />
      )}
      {adding?.what === 'shared' && (
        <SharedMetricsDialog
          taken={draft.shared.map(({ id }) => id)}
          pending={false}
          error={null}
          onAdd={(metrics) => {
            onChange({ shared: [...draft.shared, ...metrics.map(({ id }) => ({ id, role }))] })
            close()
          }}
          onClose={close}
        />
      )}
    </div>
  )
}

const GUIDE: Record<Step, { title: string; tips: string[] }> = {
  about: {
    title: 'Feature flags',
    tips: [
      'Every experiment uses a feature flag. Your code asks for it and gets the variant of the person.',
      'Choose a key that says what you test. It cannot be changed later.',
      'A good hypothesis names the change, the result that you expect, and the reason.',
    ],
  },
  variants: {
    title: 'Variants',
    tips: [
      'The control group sees what you have today. All others are compared with it.',
      'Two variants are usually enough. Each further one needs more people and more time.',
      'Equal shares give the clearest result for the same number of people.',
      'With a lower rollout percentage, fewer people see the change, and the experiment takes longer.',
    ],
  },
  analytics: {
    title: 'Measuring impact',
    tips: [
      'Choose one primary metric that decides about the experiment before you launch it.',
      'Secondary metrics show side effects. Do not decide by them alone.',
      'Shared metrics can be used in several experiments, so that all measure the same.',
      'You can also add metrics after you have saved the draft.',
    ],
  },
}

function Guide({ step }: { step: Step }) {
  const { title, tips } = GUIDE[step]
  return (
    <aside aria-label="Guide" className="rounded-lg border border-line bg-surface p-4 lg:sticky lg:top-16">
      <h2 className="font-semibold">{title}</h2>
      <ul className="mt-2 flex list-disc flex-col gap-2 pl-4 text-muted">
        {tips.map((tip) => (
          <li key={tip}>{tip}</li>
        ))}
      </ul>
    </aside>
  )
}
