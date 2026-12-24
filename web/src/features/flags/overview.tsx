import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { ChevronDown, ChevronRight, Globe, ListVideo, Monitor, Pencil, Plus, Server } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { projectPath, request } from '@/api/request'
import { useTeamId } from '@/app/session'
import { AppLink } from '@/components/app-link'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { Dialog } from '@/components/dialog'
import { useCohortChoices } from '@/components/property-filter/api'
import { LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { TimeAgo } from '@/components/time'
import { RecordingsFor } from '@/features/replay/recordings-list'
import { formatDateTime } from '@/lib/format'

import { type Condition, type FeatureFlag, flagKey } from './api'
import { FlagCode } from './code'
import { ConditionList } from './conditions'
import { RUNTIMES } from './flag-form'
import { letterOf, Mark } from './lettermark'
import { insightOfFlag } from './links'
import { HIDDEN, isEnrolled, kindOf, variantsOf } from './model'

const KINDS = {
  boolean: ['Boolean', 'Release toggle (boolean) with optional static payload'],
  variants: ['Multivariate', 'Multiple variants with rollout percentages (A/B/n test)'],
  config: ['Remote config', 'Single payload without feature flag logic'],
} as const
const RUNTIME_ICONS = {
  all: <Globe size={16} aria-hidden />,
  client: <Monitor size={16} aria-hidden />,
  server: <Server size={16} aria-hidden />,
}

const showPayload = (payload: unknown): string =>
  payload === HIDDEN ? 'Encrypted' : typeof payload === 'string' ? pretty(payload) : JSON.stringify(payload, null, 2)
function pretty(text: string): string {
  try {
    return JSON.stringify(JSON.parse(text), null, 2)
  } catch {
    return text
  }
}

interface CardProps {
  label: string
  flag: FeatureFlag
  /** Why it is not edited here. */
  lockedBy?: string | undefined
  children: ReactNode
}

/** A part of the flag to read, with a pencil that leads to the form. */
function Card({ label, flag, lockedBy, children }: CardProps) {
  const teamId = useTeamId()
  const reason = !flag.can_edit ? 'You may not edit this flag.' : lockedBy
  return (
    <section aria-label={label} className="relative rounded-lg border border-line bg-surface p-4">
      {!flag.deleted && (
        <div className="absolute top-2.5 right-2.5">
          {reason === undefined ? (
            <LinkButton
              size="sm"
              variant="ghost"
              aria-label={`Edit ${label.toLowerCase()}`}
              icon={<Pencil size={14} aria-hidden />}
              to="/project/$teamId/feature_flags/$flagId/edit"
              params={{ teamId, flagId: String(flag.id) }}
            />
          ) : (
            <Button size="sm" variant="ghost" aria-label={`Edit ${label.toLowerCase()}`} icon={<Pencil size={14} aria-hidden />} disabledReason={reason} />
          )}
        </div>
      )}
      <div className="flex flex-col gap-4">{children}</div>
    </section>
  )
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-1">
      <span className="font-medium">{label}</span>
      {children}
    </div>
  )
}

interface OverviewProps {
  flag: FeatureFlag
  teamId: number
  onToggle: () => void
}

/** What the flag is and who gets it, as on one sheet. */
export function Overview({ flag, teamId, onToggle }: OverviewProps) {
  const { filters } = flag
  const kind = kindOf(flag)
  const variants = variantsOf(filters)
  const payloads = filters?.payloads ?? {}
  const conditions = useNamedCohorts(teamId, filters?.groups ?? [])
  const runtime = RUNTIMES.find(({ value }) => value === flag.evaluation_runtime)
  const experiment = flag.experiment_set_metadata.find(({ running }) => running)
  const [name, about] = KINDS[kind]
  const [watching, setWatching] = useState(false)
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-start gap-4">
        <div className="flex min-w-72 flex-1 flex-col gap-4">
          <section aria-label="Status" className="rounded-lg border border-line bg-surface p-4">
            {flag.deleted ? (
              <span className="flex items-center justify-between font-medium">
                Status <Badge tone="danger">Deleted</Badge>
              </span>
            ) : (
              <Switch
                label="Enable feature flag"
                checked={flag.active}
                disabled={!flag.can_edit || flag.archived}
                {...(flag.archived && { hint: 'Unarchive the flag first.' })}
                onChange={onToggle}
              />
            )}
          </section>
          <Card label="Advanced options" flag={flag}>
            <h2 className="text-base font-semibold">Advanced options</h2>
            <Fact label="Tags">
              {flag.tags.length === 0 ? (
                <span className="text-muted">No tags</span>
              ) : (
                <span className="flex flex-wrap gap-1">
                  {flag.tags.map((tag) => (
                    <Badge key={tag}>{tag}</Badge>
                  ))}
                </span>
              )}
            </Fact>
            <Fact label="Evaluation runtime">
              <span className="flex flex-wrap items-center gap-2">
                <span className="text-muted">{RUNTIME_ICONS[flag.evaluation_runtime]}</span>
                {runtime?.label}
                <Badge>{runtime?.description}</Badge>
              </span>
            </Fact>
            {kind !== 'config' && (
              <Fact label="Persistence">
                <span className="text-muted">
                  {flag.ensure_experience_continuity ? 'Persists across authentication steps' : 'Does not persist across authentication steps'}
                </span>
              </Fact>
            )}
          </Card>
          {kind !== 'config' && (
            <section aria-label="Related insights" className="flex flex-col gap-3 rounded-lg border border-line bg-surface p-4">
              <div className="flex items-center justify-between gap-2">
                <h2 className="text-base font-semibold">Related insights</h2>
                <Button size="sm" icon={<ListVideo size={14} aria-hidden />} onClick={() => setWatching(true)}>
                  View recordings
                </Button>
              </div>
              <RelatedInsights teamId={teamId} flag={flag} />
            </section>
          )}
        </div>
        <div className="flex min-w-[min(30rem,100%)] flex-2 flex-col gap-4">
          <Card label="Value" flag={flag} lockedBy={experiment && kind === 'variants' ? 'Variants are managed by the linked experiment' : undefined}>
            <Fact label="Flag type">
              <span className="flex flex-col">
                {name}
                <span className="text-xs text-muted">{about}</span>
              </span>
            </Fact>
            {kind === 'variants' ? (
              <Fact label="Variants">
                <VariantList variants={variants} payloads={payloads} />
              </Fact>
            ) : (
              <Fact label="Payload">
                {payloads.true == null ? <span className="text-muted">No payload configured</span> : <CodeBlock label="Payload" code={showPayload(payloads.true)} />}
              </Fact>
            )}
          </Card>
          {kind !== 'config' && !flag.broken && (
            <Card label="Release conditions" flag={flag} lockedBy={experiment ? 'Release conditions are managed by the linked experiment' : undefined}>
              <div>
                <h2 className="flex flex-wrap items-center gap-2 font-medium">
                  Release conditions
                  {!flag.active && <Badge>Flag disabled: SDKs receive no value</Badge>}
                </h2>
                <p className="text-muted">Condition sets are evaluated top to bottom — the first match wins.</p>
              </div>
              {filters?.early_exit === true && <Banner>Evaluation stops at the first condition set that matches, also when its rollout leaves somebody out.</Banner>}
              {isEnrolled(filters) && (
                <Banner>
                  People who joined early access come first.{' '}
                  {flag.features.map((feature) => (
                    <Link
                      key={feature.id}
                      className="text-accent underline"
                      to="/project/$teamId/early_access_features/$featureId"
                      params={{ teamId, featureId: feature.id }}
                      search={{}}
                    >
                      {feature.name}
                    </Link>
                  ))}
                </Banner>
              )}
              <div className={flag.active ? undefined : 'opacity-60'}>
                <ConditionList teamId={teamId} conditions={conditions} groupType={filters?.aggregation_group_type_index ?? null} withReach />
              </div>
              {filters?.holdout && <p className="text-muted">{filters.holdout.exclusion_percentage}% are held out of experiments and never get it.</p>}
            </Card>
          )}
        </div>
      </div>
      <FlagCode flag={flag} />
      <p className="text-xs text-muted">
        Version {flag.version}. Created {formatDateTime(flag.created_at)}
        {flag.created_by && ` by ${flag.created_by.first_name || flag.created_by.email}`}, last modified <TimeAgo value={flag.updated_at} />.
      </p>
      {watching && (
        <Dialog open size="lg" onOpenChange={setWatching} title={`Recordings of people with ${flag.key}`}>
          <RecordingsFor filter={{ flag: flag.key }} />
        </Dialog>
      )}
    </div>
  )
}

/** Flags that were copied, or made with the API, have only the ids of their cohorts. */
function useNamedCohorts(teamId: number, conditions: Condition[]): Condition[] {
  const lacksNames = conditions.some(({ properties }) => properties.some((one) => one.type === 'cohort' && !one.cohort_name))
  const cohorts = useCohortChoices(teamId, '', lacksNames).data
  return conditions.map((condition) => ({
    ...condition,
    properties: condition.properties.map((one) => {
      const name = one.type === 'cohort' ? cohorts?.find(({ id }) => id === Number(one.value))?.name : undefined
      return one.type === 'cohort' && !one.cohort_name && name ? { ...one, cohort_name: name } : one
    }),
  }))
}

function VariantList({ variants, payloads }: { variants: { key: string; name?: string | null; rollout_percentage: number }[]; payloads: Record<string, unknown> }) {
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set())
  return (
    <ul aria-label="Variants" className="flex flex-col gap-2">
      {variants.map(({ key, name, rollout_percentage: share }, index) => {
        const isOpen = open.has(key)
        return (
          <li key={key} className="rounded-md border border-line">
            <button
              type="button"
              aria-expanded={isOpen}
              onClick={() => {
                const next = new Set(open)
                if (!next.delete(key)) next.add(key)
                setOpen(next)
              }}
              className="flex w-full items-center gap-2 px-2 py-1.5 text-left"
            >
              <Mark>{letterOf(index)}</Mark>
              <span className="min-w-0 truncate font-medium">{key}</span>
              <span className="min-w-0 flex-1 truncate text-xs text-muted">{name}</span>
              <span className="text-muted">{share}%</span>
              {isOpen ? <ChevronDown size={16} aria-hidden className="text-muted" /> : <ChevronRight size={16} aria-hidden className="text-muted" />}
            </button>
            {isOpen && (
              <div className="flex flex-col gap-2 border-t border-line p-3">
                {name && <p className="wrap-anywhere">{name}</p>}
                {payloads[key] == null ? <p className="text-muted">No payload configured</p> : <CodeBlock label={`Payload of ${key}`} code={showPayload(payloads[key])} />}
              </div>
            )}
          </li>
        )
      })}
    </ul>
  )
}

interface RelatedInsight {
  short_id: string
  name: string
  description: string
  created_at: string
  updated_at: string
}

function RelatedInsights({ teamId, flag }: { teamId: number; flag: FeatureFlag }) {
  const insights = useQuery({
    queryKey: [...flagKey(teamId, flag.id), 'insights'],
    queryFn: ({ signal }) => request<RelatedInsight[]>('GET', projectPath(teamId, `feature_flags/${flag.id}/related_insights/`), { signal }),
  })
  if (insights.error) return <p className="text-muted">{insights.error.message}</p>
  if (!insights.data) return <LoadingState label="Loading insights…" />
  if (insights.data.length === 0) {
    return (
      <div className="flex flex-col items-start gap-1">
        <p className="font-medium">No insights use this flag yet</p>
        <p className="text-muted">Create an insight with this flag&apos;s breakdown to see it here.</p>
        <AppLink
          href={insightOfFlag(teamId, flag.key)}
          className="mt-1 inline-flex h-7 items-center gap-1.5 rounded-md border border-control bg-surface px-2 text-xs font-medium hover:bg-sunken"
        >
          <Plus size={14} aria-hidden />
          Create insight
        </AppLink>
      </div>
    )
  }
  return (
    <ul className="flex flex-col">
      {insights.data.map(({ short_id: id, name, description, updated_at: updated }) => (
        <li key={id}>
          <AppLink href={`/project/${teamId}/insights/${id}`} className="flex flex-col rounded-md px-2 py-1.5 hover:bg-sunken">
            <span className="font-medium wrap-anywhere">{name || 'Untitled insight'}</span>
            <span className="text-xs text-muted">
              {description || (
                <>
                  Last modified <TimeAgo value={updated} />
                </>
              )}
            </span>
          </AppLink>
        </li>
      ))}
    </ul>
  )
}
