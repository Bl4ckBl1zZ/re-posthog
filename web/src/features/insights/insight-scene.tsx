import { useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate } from '@tanstack/react-router'
import { Bell, ChevronDown, Heart, Plus, RefreshCw, TriangleAlert } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { type QueryAnswer, type QueryNode, useQueryRun } from '@/api/query'
import { environmentPath, request } from '@/api/request'
import { useCurrentProject, useTeamId } from '@/app/session'
import { StarButton } from '@/app/star'
import { ChartCaution, type ChartExports, ChartExportsSlot, type PathsLink, type PathsNode } from '@/charts'
import { BackLink } from '@/components/back-link'
import { Banner } from '@/components/banner'
import { Button, IconButton, LinkButton } from '@/components/button'
import { Menu, MenuItem } from '@/components/menu'
import { QueryView } from '@/components/query-view'
import { SceneHeader } from '@/components/scene'
import { EmptyState } from '@/components/states'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { AlertButton } from '@/features/alerts/alert-button'
import { useAlertLines } from '@/features/alerts/lines'
import { SubscriptionButton } from '@/features/alerts/subscription-button'
import { kindOf as alertKindOf } from '@/features/alerts/values'
import type { Annotation } from '@/features/annotations/api'
import { NotesMark } from '@/features/annotations/chart-notes'
import { NoteDialog, type NoteStart } from '@/features/annotations/note-dialog'
import { useNotes } from '@/features/annotations/on-charts'
import { drawnQuery } from '@/features/dashboards/names'
import { zoomedDates } from '@/features/dashboards/zoom'
import { RatesNote } from '@/features/sql/rates-note'
import { formatDateTime } from '@/lib/format'
import { useShortcut } from '@/lib/shortcuts'
import { useSettled } from '@/lib/use-settled'

import { AddToDashboard } from './add-to-dashboard'
import { createInsight, type Insight, type InsightChanges, insightQuery, updateInsight } from './api'
import { MoreValues } from './breakdown-editor'
import { Correlation } from './correlation'
import { leftOut } from './dates'
import { DisplayConfig } from './display-config'
import { keepDraft, useDraft } from './draft'
import { QueryEditor } from './editor'
import { EditorShell } from './editor-shell'
import { filesOf } from './export-chart'
import { FunnelMenu } from './funnel-menu'
import { useHiddenSeries } from './hidden'
import { ExportItems, InsightPanel } from './insight-panel'
import { InsightResult } from './insight-result'
import { withDates } from './interval'
import { useKeptActors } from './kept-actors'
import { KindTabs } from './kind-tabs'
import { ICONS } from './kinds'
import { newInsightLink } from './links'
import { LOSS_TEXT, LossBanner } from './loss'
import { LostLooks } from './lost-looks'
import { NameDialog } from './name-dialog'
import { PathMenu } from './path-menu'
import { PersonsPanel } from './persons-panel'
import { presetQuery } from './presets'
import { describeQuery, type InsightType, isInsightQuery, KINDS, newQuery, PIE_OPTIONS, runnable, sourceOf, typeOf, type UsualEvent, whatIsMissing, withSource } from './query'
import { withReadableNames } from './readable'
import { ResultLabel } from './result-label'
import type { DashboardOverrides } from './routes'
import { type AfterSave, SaveMenu } from './save-menu'
import { SourceEditor } from './source-editor'
import { DetailedResults } from './tables'
import { rememberedTestAccounts } from './test-accounts'

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)
const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value)
const hasKeys = (value: object | undefined) => value !== undefined && Object.keys(value).length > 0
/** The pages of one insight. */
const PLACES = {
  '': '/project/$teamId/insights/$shortId',
  '/edit': '/project/$teamId/insights/$shortId/edit',
  '/alerts': '/project/$teamId/insights/$shortId/alerts',
  '/subscriptions': '/project/$teamId/insights/$shortId/subscriptions',
  '/sharing': '/project/$teamId/insights/$shortId/sharing',
} as const
/** The looks beside the query, by the form of the chart. */
const vizOf = ({ vizSpecificOptions }: QueryNode): Record<string, unknown> => (isObject(vizSpecificOptions) ? vizSpecificOptions : {})

const Count = ({ value }: { value: number | undefined }) =>
  value === undefined || value === 0 ? null : <span className="rounded-sm bg-sunken px-1 text-xs text-muted tabular-nums">{value}</span>

/** An entry of a menu with a line that says what it does. */
const Described = ({ name, text, count }: { name: string; text: string; count: number | undefined }) => (
  <span className="flex min-w-0 flex-col">
    <span className="flex items-center gap-1.5">
      {name}
      <Count value={count} />
    </span>
    <span className="text-xs text-muted">{text}</span>
  </span>
)

interface InsightSceneProps {
  insight: Insight | null
  isEditing: boolean
  /** What a new one starts with. */
  start?: { type: InsightType | undefined; display: string | undefined; event: UsualEvent }
  /** A query from the address that is not saved. */
  q: QueryNode | undefined
  /** The dashboard that a new insight is made for. */
  forDashboard?: number | undefined
  /** What a new insight is called at first. */
  name?: string | undefined
  /** The dashboard that a saved one was opened from. */
  dashboard?: DashboardOverrides | undefined
}

/** One insight: only its result to look at, or with its settings beside it. */
export function InsightScene({ insight, isEditing, start: wanted, q, forDashboard, name: firstName, dashboard }: InsightSceneProps) {
  const teamId = useTeamId()
  const { team } = useCurrentProject()
  const navigate = useNavigate()
  const client = useQueryClient()

  // Made once: what somebody chooses for test users must not change the start under them.
  const [fresh] = useState((): QueryNode => {
    const withoutTests = rememberedTestAccounts(teamId) ?? team.test_account_filters_default_checked
    const event = wanted?.event ?? null
    const kind = KINDS.find(({ type }) => type === wanted?.type)?.kind ?? 'TrendsQuery'
    return withSource(null, presetQuery(wanted?.display, withoutTests, event) ?? newQuery(kind, withoutTests, event))
  })
  // Every render reads the stored query again, but only a change of its content is a new one.
  const storedText = JSON.stringify(insight?.query ?? null)
  const start = useMemo(() => (JSON.parse(storedText) as QueryNode | null) ?? fresh, [storedText, fresh])
  /** What was changed and not saved, or `null`. While somebody only looks, it is for them alone. */
  const [draft, setDraft] = useState<QueryNode | null>(() => {
    if (!q) return null
    const base = withSource(insight?.query ?? null, sourceOf(q))
    return isObject(q.vizSpecificOptions) && sourceOf(base) !== base ? { ...base, vizSpecificOptions: q.vizSpecificOptions } : base
  })
  const node = draft ?? start
  const source = sourceOf(node)
  const isQueryChanged = draft !== null && !same(draft, start)
  const setNode = (next: QueryNode) => setDraft(same(next, start) ? null : next)
  const change = (next: QueryNode) => setNode(withSource(node, next))
  const [isPinned, setPinned] = useState(false)

  /** Name and description while editing. Saved together with the query. */
  const [texts, setTexts] = useState<{ name?: string; description?: string }>(insight ? {} : { name: firstName ?? '' })
  const derived = describeQuery(node)
  const name = texts.name ?? insight?.name ?? ''
  const description = texts.description ?? insight?.description ?? ''
  const title = name || (insight || isQueryChanged || q ? derived : 'New insight')
  const isTextChanged = insight !== null && (name !== insight.name || description !== insight.description)
  const isChanged = isQueryChanged || isTextChanged

  // Not after every key: the address and the server follow a moment later.
  const settledDraft = useSettled(draft)
  const settledNode = settledDraft ?? start
  const settled = sourceOf(settledNode)
  useEffect(() => {
    const inAddress = settledDraft === null ? undefined : hasKeys(vizOf(settledDraft)) ? settledDraft : sourceOf(settledDraft)
    void navigate({ to: '.', search: (before) => ({ ...before, q: inAddress }), state: true, replace: true })
  }, [navigate, settledDraft])

  // A new one stays in this browser when somebody goes away.
  const kept = useDraft(teamId)
  const isNew = insight === null
  useEffect(() => {
    if (isNew && settledDraft && !same(settledDraft, fresh)) keepDraft(teamId, { query: settledDraft, name, at: Date.now() })
  }, [isNew, settledDraft, fresh, teamId, name])
  const isOffered = isNew && kept !== null && draft === null && settledDraft === null

  // Those of the dashboard would hide what somebody changes here.
  const hasOverrides = hasKeys(dashboard?.filtersOverride) || hasKeys(dashboard?.variablesOverride)
  const overrides = useMemo(
    () => (settledDraft === null && hasOverrides && dashboard ? { filtersOverride: dashboard.filtersOverride, variablesOverride: dashboard.variablesOverride } : undefined),
    [settledDraft, hasOverrides, dashboard],
  )
  const spec = isInsightQuery(settled) ? runnable(settled) : settled
  const run = useQueryRun(teamId, spec && { query: spec, ...overrides })
  // Only of what is shown in the editor, which may be ahead.
  const isOfDraft = !run.isOutdated && isInsightQuery(source) && same(runnable(source), spec)
  // Looks count at once. Two changes right after each other would else both begin with the look of before, and lose the first.
  const drawnNode = drawnQuery(isOfDraft ? node : settledNode, overrides?.filtersOverride)
  const drawnSource = sourceOf(drawnNode)
  const drawn = isInsightQuery(drawnSource) ? drawnSource : null
  const answered = run.data?.results
  const results = useMemo(() => (drawn ? withReadableNames(drawn, answered) : answered), [drawn, answered])

  const lines = useAlertLines(teamId, insight && { id: insight.id, query: settledNode })
  const notes = useNotes(teamId, settledNode, { insight: insight?.id ?? null, dashboards: insight?.dashboards ?? [] })
  const [writing, setWriting] = useState<{ note: Annotation | null; start: NoteStart } | null>(null)
  const place = insight ? { insight: { id: insight.id, name: title } } : {}
  const [actors, setActors] = useKeptActors('insight')
  const canKeep = isEditing && !overrides && isOfDraft
  const series = useHiddenSeries(drawn, results, canKeep ? change : undefined)
  const chart = useRef<ChartExports | null>(null)
  const files = filesOf({ chart, answer: run.data, title, isLossy: Boolean(insight?.import_loss) })
  const [open, setOpen] = useState<'copy' | 'dashboards' | null>(null)
  const [isSourceShown, setSourceShown] = useState(false)

  const link = { params: { teamId, shortId: insight?.short_id ?? '' } }
  const goTo = (to: keyof typeof PLACES) => navigate({ to: PLACES[to], ...link, search: true, ignoreBlocker: true })
  const refreshLists = () => client.invalidateQueries({ queryKey: ['insights', teamId, 'list'] })
  const keepSaved = (saved: Insight) => {
    client.setQueryData(insightQuery(teamId, saved.short_id).queryKey, saved)
    void refreshLists()
  }
  const problem = isInsightQuery(source) ? whatIsMissing(source) : null

  const create = useMutation({
    mutationFn: ({ name: newName, isCopy }: { name: string; after: AfterSave; isCopy: boolean }) =>
      createInsight(teamId, {
        name: newName,
        description,
        query: node,
        ...(isCopy && insight ? { copy_of: insight.id, tags: insight.tags } : forDashboard !== undefined && { dashboards: [forDashboard] }),
      }),
    onSuccess: async (created, { after, isCopy }) => {
      keepSaved(created)
      if (!isCopy) keepDraft(teamId, null)
      if (forDashboard !== undefined && !isCopy) void client.invalidateQueries({ queryKey: ['dashboards', teamId] })
      setOpen(null)
      toast.success('Insight saved')
      const params = { teamId, shortId: created.short_id }
      if (after === 'edit') await navigate({ to: '/project/$teamId/insights/$shortId/edit', params, ignoreBlocker: true })
      else if (forDashboard !== undefined && !isCopy) await navigate({ to: '/project/$teamId/dashboard/$dashboardId', params: { teamId, dashboardId: forDashboard }, ignoreBlocker: true })
      else await navigate({ to: '/project/$teamId/insights/$shortId', params, ignoreBlocker: true })
    },
    onError: (error, { isCopy }) => {
      // The window for the name shows its own.
      if (!isCopy) toast.error('The insight was not saved', error.message)
    },
  })
  const update = useMutation({
    mutationFn: (changes: InsightChanges) => updateInsight(teamId, insight?.short_id ?? '', changes),
    onSuccess: (saved, changes) => {
      keepSaved(saved)
      if (changes.import_loss === null || changes.query || changes.name !== undefined) void client.invalidateQueries({ queryKey: ['dashboards', teamId] })
    },
  })
  const save = async (after: AfterSave) => {
    if (problem !== null || create.isPending || update.isPending) return
    if (!insight) return create.mutate({ name, after, isCopy: false })
    if (!isChanged) return
    const changes: InsightChanges = {
      ...(isQueryChanged && { query: node }),
      ...(name !== insight.name && { name }),
      ...(description !== insight.description && { description }),
    }
    try {
      await update.mutateAsync(changes)
    } catch (error) {
      toast.error('The insight was not saved', error instanceof Error ? error.message : undefined)
      return
    }
    // What was changed while it was on its way stays.
    setDraft((now) => (same(now, node) ? null : now))
    setTexts((now) => (same(now, texts) ? {} : now))
    toast.success('Insight saved')
    if (after === 'edit') return
    if (after === 'view' && dashboard?.id !== undefined) {
      await navigate({ to: '/project/$teamId/dashboard/$dashboardId', params: { teamId, dashboardId: dashboard.id }, ignoreBlocker: true })
      return
    }
    await navigate({ to: '/project/$teamId/insights/$shortId', ...link, search: { dashboard }, ignoreBlocker: true })
    if (after === 'dashboards') setOpen('dashboards')
  }
  const cancel = () => {
    setDraft(null)
    setTexts({})
    setPinned(false)
    void navigate({ to: '/project/$teamId/insights/$shortId', ...link, search: { dashboard }, ignoreBlocker: true })
  }
  /** Saved at once, with a way back. */
  const updateNow = async (changes: Pick<InsightChanges, 'name' | 'description' | 'tags' | 'favorited'>) => {
    if (!insight) return
    const before = Object.fromEntries(Object.keys(changes).map((key) => [key, insight[key as keyof Insight]])) as InsightChanges
    await update.mutateAsync(changes)
    if ('favorited' in changes) return
    toast.undo('Updated insight', () => update.mutateAsync(before))
  }
  const setText = (key: 'name' | 'description') => (value: string) => {
    if (!isEditing) return updateNow({ [key]: value })
    setTexts((now) => ({ ...now, [key]: value }))
    return Promise.resolve()
  }
  const duplicate = async () => {
    if (!insight) return
    const copy = await createInsight(teamId, { name: `${insight.name || derived} (copy)`, description: insight.description, tags: insight.tags, query: insight.query ?? node, copy_of: insight.id })
    keepSaved(copy)
    toast.success('Insight duplicated')
    await navigate({ to: '/project/$teamId/insights/$shortId/edit', params: { teamId, shortId: copy.short_id } })
  }
  const setDeleted = async (deleted: boolean) => {
    await updateInsight(teamId, insight?.short_id ?? '', { deleted })
    void refreshLists()
    void client.invalidateQueries({ queryKey: ['dashboards', teamId] })
  }
  const remove = useMutation({
    mutationFn: () => setDeleted(true),
    onSuccess: async () => {
      toast.undo(`${title} has been deleted`, () => setDeleted(false))
      if (dashboard?.id !== undefined) await navigate({ to: '/project/$teamId/dashboard/$dashboardId', params: { teamId, dashboardId: dashboard.id }, ignoreBlocker: true })
      else await navigate({ to: '/project/$teamId/insights', params: { teamId }, ignoreBlocker: true })
    },
    onError: (error) => toast.error('Could not delete the insight', error.message),
  })
  const openAsSql = async () => {
    const wantedQuery = isInsightQuery(source) ? (runnable(source) ?? source) : source
    const { results: texts } = await request<QueryAnswer<string[]>>('POST', environmentPath(teamId, 'query/'), { body: { query: { kind: 'InsightSqlQuery', source: wantedQuery } } })
    const href = newInsightLink(teamId, { kind: 'HogQLQuery', query: texts.join(';\n\n') }, { dashboard: forDashboard })
    await navigate({ href } as Parameters<typeof navigate>[0])
  }
  const showSource = (shown: boolean) => {
    setSourceShown(shown)
    if (shown && !isEditing) void goTo('/edit')
  }

  useShortcut('e', 'Edit the insight', () => void goTo('/edit'), { enabled: !isEditing, group: 'Insights' })
  useShortcut('mod+alt+s', 'Save the insight', () => void save('view'), { enabled: isEditing, group: 'Insights' })
  useShortcut('mod+alt+r', 'Refresh the insight', run.refresh, { group: 'Insights' })

  const Icon = ICONS[typeOf(node)]
  const canAlert = insight !== null && alertKindOf(insight.query ?? node) !== null
  const actions = isEditing ? (
    <>
      {insight && <Button onClick={cancel}>Cancel</Button>}
      <SaveMenu
        isSaved={insight !== null}
        isChanged={isChanged}
        isSaving={create.isPending || update.isPending}
        forDashboard={forDashboard !== undefined}
        problem={problem}
        onSave={(after) => void save(after)}
        onSaveAs={() => {
          create.reset()
          setOpen('copy')
        }}
      />
    </>
  ) : (
    <>
      {insight && <StarButton type="insight" ref={insight.short_id} name={title} href={`insights/${insight.short_id}`} />}
      <IconButton
        variant="secondary"
        label={insight?.favorited ? 'Remove from favourites' : 'Add to favourites'}
        aria-pressed={insight?.favorited ?? false}
        icon={<Heart size={14} aria-hidden fill={insight?.favorited ? 'currentColor' : 'none'} className={insight?.favorited ? 'text-danger' : undefined} />}
        onClick={() => void updateNow({ favorited: !insight?.favorited }).catch((error: Error) => toast.error('Could not save', error.message))}
      />
      <Button icon={<Plus size={14} aria-hidden />} onClick={() => setOpen('dashboards')}>
        Add to dashboard
      </Button>
      {insight && !canAlert && (
        <SubscriptionButton
          kind="insight"
          id={insight.id}
          name={title}
          render={(_open, count) => (
            <Button icon={<Bell size={14} aria-hidden />} onClick={() => void goTo('/subscriptions')}>
              Subscribe
              <Count value={count} />
            </Button>
          )}
        />
      )}
      {insight && canAlert && (
        <Menu align="end" trigger={<Button icon={<Bell size={14} aria-hidden />}>Monitor</Button>}>
          {/* Both windows have addresses of their own, so the buttons only give the numbers. */}
          <AlertButton
            insightId={insight.id}
            render={(_open, count) => (
              <MenuItem icon={<TriangleAlert size={14} aria-hidden />} onSelect={() => void goTo('/alerts')}>
                <Described name="Alerts" text="Tell me when the insight meets a condition" count={count} />
              </MenuItem>
            )}
          />
          <SubscriptionButton
            kind="insight"
            id={insight.id}
            name={title}
            render={(_open, count) => (
              <MenuItem icon={<Bell size={14} aria-hidden />} onSelect={() => void goTo('/subscriptions')}>
                <Described name="Subscriptions" text="Send me a report again and again" count={count} />
              </MenuItem>
            )}
          />
        </Menu>
      )}
      <LinkButton variant="primary" to="/project/$teamId/insights/$shortId/edit" {...link} search>
        Edit
      </LinkButton>
    </>
  )

  const editorProps = {
    teamId,
    results: isOfDraft ? run.data?.results : undefined,
    onChange: change,
    vizOptions: vizOf(node)[PIE_OPTIONS] as { hideAggregation?: boolean } | undefined,
    onVizOptions: (options: { hideAggregation: boolean }) => setNode({ ...node, vizSpecificOptions: { ...vizOf(node), [PIE_OPTIONS]: { ...(vizOf(node)[PIE_OPTIONS] as object), ...options } } }),
  }
  const editor = !isEditing ? null : (
    <div className="flex min-w-0 flex-col gap-3">
      {isSourceShown || !isInsightQuery(source) ? <SourceEditor query={node} onChange={setNode} /> : <QueryEditor {...editorProps} query={source} />}
    </div>
  )
  const zoom = (from: string, to: string) => {
    if (!isInsightQuery(source)) return
    const dates = zoomedDates(from, to, source.interval ?? 'day')
    if (dates) change(withDates(source, { ...source.dateRange, ...dates }, isPinned))
  }
  return (
    <>
      <SceneHeader
        name={title}
        onRename={setText('name')}
        description={description}
        onDescribe={setText('description')}
        icon={<Icon size={18} aria-hidden />}
        back={
          <BackLink to="/project/$teamId/insights" memoryKey="insights">
            Insights
          </BackLink>
        }
        actions={actions}
      />
      <InsightPanel
        insight={insight}
        title={title}
        query={node}
        files={files}
        columns={run.data?.columns}
        isSourceShown={isEditing && isSourceShown}
        onSource={showSource}
        onChange={updateNow}
        onDuplicate={duplicate}
        onDashboards={() => setOpen('dashboards')}
        onShare={() => void goTo('/sharing')}
        onSql={openAsSql}
        onDelete={() => remove.mutate()}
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
        {hasOverrides && draft === null && (
          <Banner>
            <span className="flex flex-wrap items-center gap-2">
              <span className="flex-1 basis-80">
                You are viewing this insight with the filters of{' '}
                {dashboard?.id === undefined ? (
                  'a dashboard'
                ) : (
                  <Link to="/project/$teamId/dashboard/$dashboardId" params={{ teamId, dashboardId: dashboard.id }} className="text-accent hover:underline">
                    a dashboard
                  </Link>
                )}
                . What you change here starts from the insight as it is saved.
              </span>
              <Button size="sm" onClick={() => void navigate({ to: '.', search: (before) => ({ ...before, dashboard: dashboard?.id === undefined ? undefined : { id: dashboard.id } }), replace: true })}>
                Discard overrides
              </Button>
            </span>
          </Banner>
        )}
        {isEditing && isInsightQuery(source) && (
          <KindTabs
            query={source}
            onChange={change}
            onSql={() =>
              void openAsSql().catch(() => navigate({ to: '/project/$teamId/sql', params: { teamId }, search: { dashboard: forDashboard } }))
            }
          />
        )}
        {isOffered && kept && (
          <p className="text-muted">
            You have an unsaved insight from {formatDateTime(new Date(kept.at))}.{' '}
            <button
              type="button"
              className="rounded-sm text-accent hover:underline"
              onClick={() => {
                setDraft(withSource(null, sourceOf(kept.query)))
                if (kept.name) setTexts({ name: kept.name })
              }}
            >
              Click here to view it.
            </button>
          </p>
        )}
        <EditorShell editor={editor}>
          <section aria-label="Result" className="min-w-0 rounded-lg border border-line bg-surface">
            {isInsightQuery(source) && <DisplayConfig {...editorProps} query={source} isPinned={isPinned} onPin={setPinned} />}
            <div className="flex min-h-9 flex-wrap items-center justify-between gap-x-4 gap-y-1 border-b border-line px-4 py-1 text-xs text-muted">
              <span className="flex flex-wrap items-center gap-1">
                {run.data && !run.isRunning && !run.isOutdated && (
                  <>
                    <span>
                      Computed <TimeAgo value={run.data.last_refresh} />
                    </span>
                    <span aria-hidden>•</span>
                    <Button size="sm" variant="ghost" icon={<RefreshCw size={12} aria-hidden />} onClick={run.refresh}>
                      Refresh
                    </Button>
                  </>
                )}
                {isInsightQuery(source) && leftOut(source.dateRange).map((note) => <span key={note}>• {note}</span>)}
                {!isEditing && isQueryChanged && (
                  <Button size="sm" variant="ghost" title="Shows the insight as it is saved" onClick={() => setDraft(null)}>
                    Reset
                  </Button>
                )}
              </span>
              <span className="flex items-center gap-2">
                {drawn && !run.isOutdated && <ResultLabel query={drawn} results={results} />}
                {run.data && (
                  <Menu align="end" trigger={<Button size="sm" variant="ghost">Export<ChevronDown size={12} aria-hidden /></Button>}>
                    <ExportItems files={files} />
                    <MenuItem onSelect={files.copyImage}>Copy image</MenuItem>
                  </Menu>
                )}
              </span>
            </div>
            <QueryView run={run} quiet minHeight="26rem" idle={<EmptyState title="Nothing to calculate yet">{isInsightQuery(settled) && whatIsMissing(settled)}</EmptyState>}>
              {(answer) => (
                <div className="px-4 pt-3 pb-4">
                  <ChartCaution value={insight?.import_loss ? LOSS_TEXT : null}>
                    <ChartExportsSlot value={chart}>
                      <InsightResult
                        query={drawnNode}
                        results={results}
                        columns={answer.columns}
                        types={answer.types}
                        title={title}
                        timezone={answer.timezone || team.timezone}
                        computedAt={answer.last_refresh}
                        height={isEditing ? 400 : 460}
                        toolbar={false}
                        lines={lines}
                        notes={notes}
                        series={series}
                        onPick={setActors}
                        {...(!overrides && { onZoom: zoom })}
                        noteSlot={(at) => (
                          <NotesMark place={at} onNew={(day) => setWriting({ note: null, start: { ...place, day } })} onEdit={(note) => setWriting({ note, start: place })} />
                        )}
                        {...(drawn?.kind === 'FunnelsQuery' && !overrides && { stepSlot: (step: number) => <FunnelMenu teamId={teamId} query={drawn} step={step} /> })}
                        {...(drawn?.kind === 'PathsQuery' && {
                          nodeSlot: (at: PathsNode) => (
                            <PathMenu teamId={teamId} node={at} query={drawn} links={(results ?? []) as PathsLink[]} onChange={isEditing && !overrides ? change : undefined} onPick={setActors} />
                          ),
                        })}
                      />
                    </ChartExportsSlot>
                  </ChartCaution>
                  <RatesNote teamId={teamId} query={settled} />
                  {!overrides && drawn?.kind === 'FunnelsQuery' && <Correlation teamId={teamId} query={drawn} onPick={setActors} />}
                </div>
              )}
            </QueryView>
            {drawn && run.data && !run.isOutdated && <MoreValues query={drawn} hasMore={run.data.hasMore} onChange={overrides ? undefined : change} />}
          </section>
          {drawn && run.data && !run.isOutdated && (
            <ChartCaution value={insight?.import_loss ? LOSS_TEXT : null}>
              <DetailedResults query={drawn} onChange={canKeep ? change : undefined} results={results} title={title} series={series} onPick={setActors} />
            </ChartCaution>
          )}
        </EditorShell>
      </div>
      <PersonsPanel teamId={teamId} actors={actors} onClose={() => setActors(null)} overrides={overrides} />
      {writing && <NoteDialog {...writing} onClose={() => setWriting(null)} />}
      {insight && <AddToDashboard insightId={insight.id} open={open === 'dashboards'} onClose={() => setOpen(null)} />}
      {open === 'copy' && insight && (
        <NameDialog
          title="Save as new insight"
          submit="Save"
          name={`${name || derived} (copy)`}
          isSaving={create.isPending}
          error={create.error}
          onSave={(newName) => create.mutate({ name: newName, after: 'view', isCopy: true })}
          onClose={() => setOpen(null)}
        />
      )}
      <UnsavedGuard when={isEditing && insight !== null && isChanged} />
    </>
  )
}
