import { useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { Copy, ExternalLink, RefreshCw, Settings2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Field, Input } from '@/components/field'
import { toast } from '@/components/toast'
import { Tooltip } from '@/components/tooltip'
import { AskDialog } from '@/features/flags/ask-dialog'
import { copyKey } from '@/features/flags/flag-actions'
import { formatDateTime, formatRelative, plural } from '@/lib/format'
import { fromLocalInput, toLocalInput } from '@/lib/zoned'

import { useAnswers } from './answers'
import { type Experiment, exposureSpec, healthQuery, resultSpec, shippedVariant } from './api'
import { useChange } from './experiment-actions'
import { isOld } from './metric'
import { placedMetrics } from './metric-lists'
import { RunningTimeDialog } from './planning'
import { daysLeft } from './remaining'
import { ConclusionMark, ShippedBadge, StatusBadge } from './status'

export const levelOf = ({ stats_config: stats }: Pick<Experiment, 'stats_config'>): number =>
  Number((stats.method === 'frequentist' ? 1 - (stats.frequentist?.alpha ?? 0.05) : (stats.bayesian?.ci_level ?? 0.95)).toFixed(4))
export const methodOf = ({ stats_config: stats }: Pick<Experiment, 'stats_config'>): string => (stats.method === 'frequentist' ? 'Frequentist' : 'Bayesian')
export const inPercent = (level: number): string => `${Number((level * 100).toFixed(2))}%`

/** The facts about an experiment that people look for first, in one line. */
export function MetaBar({ experiment }: { experiment: Experiment }) {
  const { team } = useCurrentProject()
  const [isPlanning, setPlanning] = useState(false)
  const { status, start_date: start, end_date: end, conclusion, feature_flag: flag, created_by: creator } = experiment
  const shipped = shippedVariant(experiment)
  const isLaunched = start !== null
  const left = daysLeft(experiment)
  const isFrequentist = experiment.stats_config.method === 'frequentist'
  const remaining = !isLaunched
    ? left === null
      ? 'No duration estimate'
      : `~${plural(left, 'day')} estimated`
    : left === null
      ? 'Duration pending'
      : left === 0
        ? 'Target reached'
        : `~${plural(left, 'day')} left`
  return (
    <section aria-label="About this experiment" className="flex flex-wrap items-center gap-x-5 gap-y-2 rounded-lg border border-line bg-surface px-4 py-2.5">
      <span className="flex items-center gap-1.5">
        {status === 'paused' && !experiment.archived ? (
          <Tooltip content="This experiment is paused. The linked flag is disabled and no data is collected.">
            <span tabIndex={0} className="rounded-sm">
              <StatusBadge experiment={experiment} />
            </span>
          </Tooltip>
        ) : (
          <StatusBadge experiment={experiment} />
        )}
        {shipped !== undefined && <ShippedBadge variant={shipped} />}
      </span>
      {conclusion && end !== null && (
        <Item label="Conclusion">
          <ConclusionMark value={conclusion} comment={experiment.conclusion_comment} />
        </Item>
      )}
      <Item label="Feature flag">
        <span className="font-mono text-xs wrap-anywhere">{flag.key}</span>
        <IconButton size="sm" label="Copy the key of the flag" icon={<Copy size={12} aria-hidden />} onClick={() => copyKey(flag.key)} />
        <Link
          to="/project/$teamId/feature_flags/$flagId"
          params={{ teamId: team.id, flagId: String(flag.id) }}
          search={{}}
          aria-label="Open the feature flag"
          className="rounded-sm text-muted hover:text-text"
        >
          <ExternalLink size={12} aria-hidden />
        </Link>
      </Item>
      <Tooltip
        content={
          isFrequentist
            ? 'Frequentist: a p-value says how likely a difference like this is by chance alone.'
            : 'Bayesian: the results say how likely each variant is better than the baseline.'
        }
      >
        <span tabIndex={0} className="rounded-sm">
          {methodOf(experiment)} · {inPercent(levelOf(experiment))}
        </span>
      </Tooltip>
      {isLaunched && (
        <span className="flex items-center gap-1">
          <DateButton experiment={experiment} which="start_date" value={start} />
          <span aria-hidden className="text-muted">
            →
          </span>
          {end === null ? <span>Present</span> : <DateButton experiment={experiment} which="end_date" value={end} />}
        </span>
      )}
      {end === null && (
        <span className="flex items-center gap-1">
          <span>{remaining}</span>
          <IconButton
            size="sm"
            label={isLaunched ? 'Running time' : 'Estimate running time'}
            icon={<Settings2 size={14} aria-hidden />}
            onClick={() => setPlanning(true)}
          />
        </span>
      )}
      {isLaunched && end === null && <Refresh experiment={experiment} />}
      <span className="flex-1" />
      {creator && <span className="text-xs text-muted">Created by {creator.first_name || creator.email}</span>}
      {isPlanning && <RunningTimeDialog experiment={experiment} onClose={() => setPlanning(false)} />}
    </section>
  )
}

function Item({ label, children }: { label: string; children: ReactNode }) {
  return (
    <span className="flex min-w-0 items-center gap-1">
      <span className="text-xs text-muted">{label}</span>
      {children}
    </span>
  )
}

const DATES = {
  start_date: { noun: 'start', title: 'Move the start date?', about: 'Results count people and events from this time on.' },
  end_date: { noun: 'end', title: 'Move the end date?', about: 'Results count events until this time.' },
} as const

function DateButton({ experiment, which, value }: { experiment: Experiment; which: keyof typeof DATES; value: string }) {
  const { team } = useCurrentProject()
  const { noun, title, about } = DATES[which]
  const [text, setText] = useState<string | null>(null)
  const change = useChange(experiment)
  const before = toLocalInput(value, team.timezone)
  const next = text ? fromLocalInput(text, team.timezone) : null
  const other = which === 'start_date' ? experiment.end_date : experiment.start_date
  const problem = !next
    ? 'Choose a time'
    : text === before
      ? 'No changes to save'
      : next.getTime() > Date.now()
        ? 'It must be in the past'
        : other !== null && (which === 'start_date' ? next.getTime() >= Date.parse(other) : next.getTime() <= Date.parse(other))
          ? 'The end must be after the start'
          : undefined
  const close = () => setText(null)
  return (
    <>
      <button
        type="button"
        aria-label={`Change the ${noun} date, now ${formatDateTime(value, team.timezone)}`}
        onClick={() => {
          change.reset()
          setText(before)
        }}
        className="rounded-sm tabular-nums underline decoration-dotted underline-offset-4 hover:text-accent"
      >
        {formatDateTime(value, team.timezone)}
      </button>
      {text !== null && (
        <AskDialog
          open
          onClose={close}
          title={title}
          error={change.error}
          actions={
            <>
              <Button onClick={close}>Cancel</Button>
              <Button
                variant="primary"
                loading={change.isPending}
                disabledReason={problem}
                onClick={() =>
                  next &&
                  change.mutate(
                    which === 'start_date' ? { start_date: next.toISOString() } : { end_date: next.toISOString() },
                    {
                      onSuccess: () => {
                        close()
                        toast.success(`The ${noun} date is changed`)
                      },
                    },
                  )
                }
              >
                Save
              </Button>
            </>
          }
        >
          <p>{about} All results are calculated again.</p>
          <Field label={`${which === 'start_date' ? 'Start' : 'End'} date (${team.timezone})`}>
            <Input type="datetime-local" value={text} onValueChange={setText} />
          </Field>
        </AskDialog>
      )}
    </>
  )
}

/** All results of the page at once. */
function Refresh({ experiment }: { experiment: Experiment }) {
  const metrics = [...placedMetrics(experiment, 'primary'), ...placedMetrics(experiment, 'secondary')]
  const specs = [
    exposureSpec(experiment.id, experiment.version),
    ...metrics.flatMap(({ metric }) => (isOld(metric) ? [] : [resultSpec(experiment, metric)])),
  ]
  const { running, refreshed, refresh } = useAnswers(specs)
  const { team } = useCurrentProject()
  const client = useQueryClient()
  // The warnings above are about the same events.
  const refreshAll = () => Promise.all([refresh(), client.invalidateQueries({ queryKey: healthQuery(team.id, experiment).queryKey })])
  const isBusy = running > 0
  return (
    <Button
      size="sm"
      variant="ghost"
      disabled={isBusy}
      icon={<RefreshCw size={14} aria-hidden className={isBusy ? 'animate-spin motion-reduce:animate-none' : undefined} />}
      onClick={() => void refreshAll().catch((error: unknown) => toast.error('Not all results were refreshed', error instanceof Error ? error.message : undefined))}
    >
      {isBusy ? (
        `Loading ${specs.length - running} of ${specs.length} results…`
      ) : refreshed === undefined ? (
        'Refresh'
      ) : (
        <>
          Refreshed {formatRelative(refreshed)}
        </>
      )}
    </Button>
  )
}
