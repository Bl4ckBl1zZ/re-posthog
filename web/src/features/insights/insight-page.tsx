import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useParams, useSearch } from '@tanstack/react-router'
import { Copy, Ellipsis, History, LayoutDashboard, Pencil, Save, Share2, Star, Trash2 } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { type QueryNode, useQueryRun } from '@/api/query'
import { ApiError } from '@/api/request'
import { useCurrentProject, useTeamId } from '@/app/session'
import { ChartCaution } from '@/charts'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton, LinkButton } from '@/components/button'
import { CodeEditor } from '@/components/code-editor'
import { ConfirmDialog } from '@/components/dialog'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { PageHeader, Panel } from '@/components/page'
import { QueryView } from '@/components/query-view'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { useAlertLines } from '@/features/alerts/lines'
import { useNotes } from '@/features/annotations/on-charts'
import { MessagesMenu } from '@/features/alerts/messages-menu'
import { drawnQuery } from '@/features/dashboards/names'
import { SharingDialog } from '@/features/dashboards/sharing-dialog'
import { RatesNote } from '@/features/sql/rates-note'
import { useSettled } from '@/lib/use-settled'

import { createInsight, type Insight, type InsightChanges, insightQuery, markViewed, updateInsight } from './api'
import { Correlation } from './correlation'
import { DashboardsDialog, DetailsDialog, HistoryPanel } from './dialogs'
import { QueryEditor, QueryToolbar } from './editor'
import { InsightResult } from './insight-result'
import { useKeptActors } from './kept-actors'
import { LOSS_TEXT, LossBanner } from './loss'
import { LostLooks } from './lost-looks'
import { PersonsPanel } from './persons-panel'
import type { DashboardOverrides } from './routes'
import {
  describeQuery,
  displayOf,
  DISPLAYS,
  type InsightKind,
  type InsightQuery,
  isInsightQuery,
  KINDS,
  newQuery,
  runnable,
  sourceOf,
  switchKind,
  whatIsMissing,
  withDisplay,
  withSource,
} from './query'

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)

export function NewInsightPage() {
  const { type, q } = useSearch({ from: '/signed-in/project/$teamId/insights/new' })
  return <InsightEditor key={type ?? ''} insight={null} type={type} q={q} />
}

export function InsightPage() {
  const teamId = useTeamId()
  const { shortId } = useParams({ from: '/signed-in/project/$teamId/insights/$shortId' })
  const { q, dashboard } = useSearch({ from: '/signed-in/project/$teamId/insights/$shortId' })
  const { data, error, refetch } = useQuery(insightQuery(teamId, shortId))
  const id = data?.id
  useEffect(() => {
    // Only for the list of what someone looked at last, so nobody needs to know when it fails.
    if (id !== undefined) markViewed(teamId, id).catch(() => undefined)
  }, [teamId, id])
  if (error && !data) {
    if (error instanceof ApiError && error.status === 404) {
      return (
        <EmptyState
          isPage
          title="This insight does not exist"
          action={
            <LinkButton to="/project/$teamId/insights" params={{ teamId }}>
              All insights
            </LinkButton>
          }
        >
          It may have been deleted, or it belongs to another project.
        </EmptyState>
      )
    }
    return <ErrorState isPage error={error} onRetry={() => void refetch()} />
  }
  if (!data) return <LoadingState />
  return <InsightEditor key={shortId} insight={data} q={q} dashboard={dashboard} />
}

type Open = 'details' | 'copy' | 'dashboards' | 'history' | 'share' | 'delete' | null

interface InsightEditorProps {
  insight: Insight | null
  type?: string | undefined
  /** A query from the address that is not saved. */
  q: QueryNode | undefined
  /** Of the dashboard that it was opened from. */
  dashboard?: DashboardOverrides | undefined
}

function InsightEditor({ insight, type, q, dashboard }: InsightEditorProps) {
  const teamId = useTeamId()
  const { team } = useCurrentProject()
  const withoutTests = team.test_account_filters_default_checked
  const navigate = useNavigate()
  const client = useQueryClient()
  const stored = insight?.query ?? null
  // Every render reads the stored query again, but only a change of its content is a new one.
  const storedText = JSON.stringify(stored && sourceOf(stored))
  const start = useMemo<QueryNode>(() => {
    const query = JSON.parse(storedText) as QueryNode | null
    return query ?? newQuery(KINDS.find((item) => item.type === type)?.kind ?? 'TrendsQuery', withoutTests)
  }, [storedText, type, withoutTests])
  /** What was changed and not saved, or `null`. */
  const [draft, setDraft] = useState<QueryNode | null>(() => (q ? sourceOf(q) : null))
  const source = draft ?? start
  const isDirty = draft !== null && !same(draft, start)
  const change = (next: QueryNode) => setDraft(same(next, start) ? null : next)

  // Not after every key: the address and the server follow a moment later.
  const settledDraft = useSettled(draft)
  const settled = settledDraft ?? start
  useEffect(() => {
    void navigate({ to: '.', search: (before) => ({ ...before, q: settledDraft ?? undefined }), state: true, replace: true })
  }, [navigate, settledDraft])

  const spec = isInsightQuery(settled) ? runnable(settled) : settled
  // They would hide what somebody changes here.
  const overrides = settledDraft === null ? dashboard : undefined
  const run = useQueryRun(teamId, spec && { query: spec, ...overrides })
  // Only of what is shown in the editor, which may be ahead.
  const isOfDraft = !run.isOutdated && isInsightQuery(source) && same(runnable(source), spec)
  const lines = useAlertLines(teamId, insight && { id: insight.id, query: withSource(stored, settled) })
  const notes = useNotes(teamId, settled, { insight: insight?.id ?? null, dashboards: insight?.dashboards ?? [] })
  const [actors, setActors] = useKeptActors('insight')
  const [open, setOpen] = useState<Open>(null)
  const close = () => setOpen(null)

  const refreshLists = () => client.invalidateQueries({ queryKey: ['insights', teamId, 'list'] })
  const create = useMutation({
    mutationFn: (details: InsightChanges) => createInsight(teamId, { ...details, query: withSource(stored, source), ...(insight && { copy_of: insight.id }) }),
    onSuccess: async (created) => {
      client.setQueryData(insightQuery(teamId, created.short_id).queryKey, created)
      void refreshLists()
      toast.success('Insight saved')
      await navigate({
        to: '/project/$teamId/insights/$shortId',
        params: { teamId, shortId: created.short_id },
        ignoreBlocker: true,
      })
    },
  })
  const update = useMutation({
    mutationFn: (changes: InsightChanges) => updateInsight(teamId, insight?.short_id ?? '', changes),
    onSuccess: (saved, changes) => {
      client.setQueryData(insightQuery(teamId, saved.short_id).queryKey, saved)
      void refreshLists()
      void client.invalidateQueries({ queryKey: ['insights', teamId, 'history', saved.short_id] })
      if (changes.dashboards || changes.import_loss === null) void client.invalidateQueries({ queryKey: ['dashboards', teamId] })
      if (changes.query) {
        // What was changed while it was on its way stays.
        const sent = sourceOf(changes.query)
        setDraft((now) => (same(now, sent) ? null : now))
      }
      if (changes.query || changes.name !== undefined || changes.dashboards) toast.success('Saved')
      close()
    },
    onError: (error, changes) => {
      if (changes.query || changes.favorited !== undefined) toast.error('Could not save', error.message)
    },
  })
  const setDeleted = async (deleted: boolean) => {
    await updateInsight(teamId, insight?.short_id ?? '', { deleted })
    void refreshLists()
    void client.invalidateQueries({ queryKey: ['dashboards', teamId] })
  }
  // This page is gone when someone clicks it.
  const undoDelete = () => {
    setDeleted(false).then(
      () => toast.success('Insight restored'),
      (error: Error) => toast.error('Could not restore the insight', error.message),
    )
  }
  const remove = useMutation({
    mutationFn: () => setDeleted(true),
    onSuccess: async () => {
      toast.undoable('Insight deleted', undoDelete)
      await navigate({ to: '/project/$teamId/insights', params: { teamId }, ignoreBlocker: true })
    },
  })

  const derived = describeQuery(source)
  const title = insight ? insight.name || derived : 'New insight'
  const save = () => (insight ? update.mutate({ query: withSource(stored, source) }) : setOpen('details'))
  return (
    <>
      <PageHeader
        title={title}
        back={
          <Link to="/project/$teamId/insights" params={{ teamId }} className="hover:underline">
            Insights
          </Link>
        }
        description={
          insight &&
          (insight.description || insight.tags.length > 0) && (
            <span className="flex flex-wrap items-center gap-2">
              {insight.description}
              {insight.tags.map((tag) => (
                <Badge key={tag}>{tag}</Badge>
              ))}
            </span>
          )
        }
        actions={
          <>
            {insight && (
              <>
                <IconButton
                  label={insight.favorited ? 'Remove from favourites' : 'Add to favourites'}
                  aria-pressed={insight.favorited}
                  icon={<Star size={16} aria-hidden fill={insight.favorited ? 'currentColor' : 'none'} />}
                  onClick={() => update.mutate({ favorited: !insight.favorited })}
                />
                <MessagesMenu kind="insight" source={insight} />
                <Menu align="end" trigger={<IconButton label="More" icon={<Ellipsis size={16} aria-hidden />} />}>
                  <MenuItem icon={<Pencil size={14} aria-hidden />} onSelect={() => setOpen('details')}>
                    Name, description and tags
                  </MenuItem>
                  <MenuItem icon={<LayoutDashboard size={14} aria-hidden />} onSelect={() => setOpen('dashboards')}>
                    Add to dashboards
                  </MenuItem>
                  <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={() => setOpen('copy')}>
                    {isDirty ? 'Save as a new insight' : 'Duplicate'}
                  </MenuItem>
                  <MenuItem icon={<Share2 size={14} aria-hidden />} onSelect={() => setOpen('share')}>
                    Share
                  </MenuItem>
                  <MenuItem icon={<History size={14} aria-hidden />} onSelect={() => setOpen('history')}>
                    History
                  </MenuItem>
                  <MenuSeparator />
                  <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => setOpen('delete')}>
                    Delete
                  </MenuItem>
                </Menu>
                {isDirty && <Button onClick={() => setDraft(null)}>Discard changes</Button>}
              </>
            )}
            <Button
              variant="primary"
              icon={<Save size={14} aria-hidden />}
              onClick={save}
              disabled={(insight !== null && !isDirty) || (isInsightQuery(source) && whatIsMissing(source) !== null)}
              loading={update.isPending && update.variables?.query !== undefined}
            >
              Save
            </Button>
          </>
        }
      />
      <div className="flex min-w-0 flex-col gap-4">
        <LossBanner loss={insight?.import_loss}>
          <p className="mt-2">
            <Button size="sm" loading={update.isPending} onClick={() => update.mutate({ import_loss: null })}>
              I have checked it, hide this
            </Button>
          </p>
        </LossBanner>
        <LostLooks query={insight?.query} />
        {dashboard && draft === null && (
          <Banner>
            <span className="flex flex-wrap items-center gap-2">
              Shown with the dates, filters and variables of the dashboard. Those of the insight are below.
              <Button size="sm" onClick={() => void navigate({ to: '.', search: (before) => ({ ...before, dashboard: undefined }), replace: true })}>
                Show the insight as it is saved
              </Button>
            </span>
          </Banner>
        )}
        {isInsightQuery(source) && <KindPicker query={source} onChange={change} />}
        <div className="grid min-w-0 items-start gap-4 lg:grid-cols-[22rem_minmax(0,1fr)]">
          <div className="order-2 min-w-0 lg:order-1">
            {isInsightQuery(source) ? (
              <Panel>
                <QueryEditor teamId={teamId} query={source} onChange={change} results={isOfDraft ? run.data?.results : undefined} />
              </Panel>
            ) : source.kind === 'HogQLQuery' ? (
              <SqlEditor teamId={teamId} shortId={insight?.short_id} query={source} onChange={change} />
            ) : (
              <Panel title="Query">
                <p className="text-muted">This kind of insight ({source.kind}) can be shown, but not edited here.</p>
              </Panel>
            )}
          </div>
          <div className="order-1 min-w-0 rounded-lg border border-line bg-surface lg:sticky lg:top-4 lg:order-2">
            {isInsightQuery(source) && (
              <div className="flex flex-wrap items-center gap-2 border-b border-line p-3">
                <QueryToolbar query={source} onChange={change} />
                {source.kind === 'TrendsQuery' && <DisplayPicker query={source} onChange={change} />}
              </div>
            )}
            <QueryView
              run={run}
              minHeight="26rem"
              idle={
                <EmptyState title="Nothing to calculate yet">{isInsightQuery(settled) && whatIsMissing(settled)}</EmptyState>
              }
            >
              {(answer) => (
                <div className="p-4">
                  <ChartCaution value={insight?.import_loss ? LOSS_TEXT : null}>
                    <InsightResult
                      query={drawnQuery(withSource(stored, settled), overrides?.filtersOverride)}
                      results={answer.results}
                      columns={answer.columns}
                      types={answer.types}
                      title={insight?.name || derived}
                      timezone={answer.timezone || team.timezone}
                      computedAt={answer.last_refresh}
                      height={360}
                      lines={lines}
                      notes={notes}
                      onPick={setActors}
                    />
                  </ChartCaution>
                  <RatesNote teamId={teamId} query={settled} />
                  {!overrides && isInsightQuery(settled) && settled.kind === 'FunnelsQuery' && <Correlation teamId={teamId} query={settled} onPick={setActors} />}
                </div>
              )}
            </QueryView>
          </div>
        </div>
      </div>
      <PersonsPanel teamId={teamId} actors={actors} onClose={() => setActors(null)} overrides={overrides} />
      <DetailsDialog
        open={open === 'details'}
        onClose={close}
        title={insight ? 'Name, description and tags' : 'Save insight'}
        placeholder={derived}
        insight={insight}
        onSave={(details) => (insight ? update.mutate(details) : create.mutate(details))}
        isSaving={update.isPending || create.isPending}
        error={insight ? update.error : create.error}
      />
      {insight && (
        <>
          <DetailsDialog
            open={open === 'copy'}
            onClose={close}
            title={isDirty ? 'Save as a new insight' : 'Duplicate insight'}
            placeholder={derived}
            insight={{ ...insight, name: `${insight.name || derived} (copy)` }}
            onSave={(details) =>
              create.mutate({
                name: `${insight.name || derived} (copy)`,
                description: insight.description,
                tags: insight.tags,
                ...details,
              })
            }
            isSaving={create.isPending}
            error={create.error}
          />
          <DashboardsDialog
            teamId={teamId}
            open={open === 'dashboards'}
            onClose={close}
            insight={insight}
            onSave={update.mutate}
            isSaving={update.isPending}
            error={update.error}
          />
          <SharingDialog
            open={open === 'share'}
            onClose={close}
            of={{ kind: 'insights', id: insight.short_id }}
            name={insight.name || 'insight'}
          />
          <HistoryPanel teamId={teamId} shortId={insight.short_id} open={open === 'history'} onClose={close} />
          <ConfirmDialog
            open={open === 'delete'}
            onOpenChange={(next) => !next && close()}
            title={`Delete “${title}”?`}
            confirmLabel="Delete"
            onConfirm={() => remove.mutate()}
            pending={remove.isPending}
            error={remove.error}
          >
            {insight.dashboards.length > 0
              ? 'It also disappears from the dashboards that show it.'
              : 'Nobody can open it any more.'}
          </ConfirmDialog>
        </>
      )}
      <UnsavedGuard when={isDirty} />
    </>
  )
}

/** The kinds of insight. Going back to one brings its settings back. */
function KindPicker({ query, onChange }: { query: InsightQuery; onChange: (query: InsightQuery) => void }) {
  const [left, setLeft] = useState<Partial<Record<InsightKind, InsightQuery>>>({})
  const go = (kind: InsightKind) => {
    if (kind === query.kind) return
    setLeft({ ...left, [query.kind]: query })
    const before = left[kind]
    const { dateRange, properties, filterTestAccounts } = query
    onChange(before ? { ...before, dateRange, properties, filterTestAccounts } : switchKind(query, kind))
  }
  return (
    <div role="group" aria-label="Kind of insight" className="flex max-w-full gap-1 overflow-x-auto p-0.5">
      {KINDS.map(({ kind, label, hint }) => (
        <Button key={kind} size="sm" variant={kind === query.kind ? 'secondary' : 'ghost'} aria-pressed={kind === query.kind} title={hint} onClick={() => go(kind)}>
          {label}
        </Button>
      ))}
    </div>
  )
}

function DisplayPicker({ query, onChange }: { query: InsightQuery; onChange: (query: InsightQuery) => void }) {
  const display = displayOf(query)
  // `ActionsStackedBar` and the like are drawn, but not offered twice.
  const options = DISPLAYS.some(({ value }) => value === display) ? DISPLAYS : [...DISPLAYS, { value: display, label: display }]
  return <Select<string> inline aria-label="Chart" options={options} value={display} onChange={(next) => onChange(withDisplay(query, next))} />
}

interface SqlEditorProps {
  teamId: number
  shortId: string | undefined
  query: QueryNode
  onChange: (query: QueryNode) => void
}

function SqlEditor({ teamId, shortId, query, onChange }: SqlEditorProps) {
  const saved = typeof query.query === 'string' ? query.query : ''
  const [text, setText] = useState(saved)
  const run = () => onChange({ ...query, query: text })
  return (
    <Panel
      title="SQL"
      actions={
        <Button size="sm" onClick={run} disabled={text === saved || text.trim() === ''}>
          Run
        </Button>
      }
    >
      <CodeEditor label="SQL" value={text} onChange={setText} onSubmit={run} height="20rem" />
      {shortId !== undefined && (
        <div className="pt-3">
          <LinkButton size="sm" to="/project/$teamId/sql" params={{ teamId }} search={{ insight: shortId }}>
            Open in the SQL editor
          </LinkButton>
        </div>
      )}
    </Panel>
  )
}
