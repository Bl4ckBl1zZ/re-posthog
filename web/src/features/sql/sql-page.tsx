import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { ChevronDown, CircleAlert, CircleCheck, History as HistoryIcon, PanelLeftClose, PanelLeftOpen, Play, Plus, Save, Square, X } from 'lucide-react'
import { type PointerEvent, type ReactNode, useEffect, useMemo, useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { type QuerySpec, useQueryRun } from '@/api/query'
import { FolderOf } from '@/app/folders'
import { useCurrentProject } from '@/app/session'
import { StarButton, useRecent } from '@/app/star'
import { Button, IconButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Menu, MenuItem } from '@/components/menu'
import { Kbd } from '@/components/page'
import { isComplete } from '@/components/property-filter'
import { SceneHeader, ScenePanel, ScenePanelSection } from '@/components/scene'
import { toast } from '@/components/toast'
import { insightQuery } from '@/features/insights/api'
import { LOSS_TEXT, LossBanner } from '@/features/insights/loss'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'
import { useSettled } from '@/lib/use-settled'

import { type Address, useAddress, writeAddress } from './address'
import { complete, getInsight, type Problem, schemaQuery, type SchemaTable, updateInsight, validationQuery, type Variable, variablesQuery } from './api'
import { Review } from './diff-view'
import { type Help, SqlEditor, type SqlEditorHandle } from './editor/sql-editor'
import { EditorMenu } from './editor-menu'
import { statementAt, statementsOf, withoutEnd } from './editor/statements'
import { FiltersMenu } from './filters-menu'
import { History } from './history'
import { type Draft, emptyDraft, fromInsight, quoteName, toInsight, toQuery, usesFilters, withoutVariable } from './node'
import { startResize, useStored } from './panes'
import { RatesNote } from './rates-note'
import { Results } from './results'
import { type Candidates, SaveDialog } from './save-dialog'
import { SchemaBrowser } from './schema-browser'
import { fingerprint, isChanged, type OutputTab, type PastQuery, savedDraft, type SqlTab, useHistory, useSqlTabs, withoutInsight } from './store'
import { TabBar } from './tab-bar'
import { VariablesMenu } from './variables'
import { Versions } from './versions'

const route = getRouteApi('/signed-in/project/$teamId/sql')
const NO_VARIABLES: Variable[] = []
/** Of the tree at the left, in pixels. Dragged to less than `CLOSES`, it goes away. */
const TREE = { usual: 300, least: 200, most: 600, closes: 60 }
const EDITOR = { usual: 300, least: 100 }

export function SqlPage() {
  const { team } = useCurrentProject()
  // Another project has other tabs.
  return <Editor key={team.id} teamId={team.id} timezone={team.timezone} />
}

/** Unfinished filters stay in the menu and out of the query. */
const runnable = (draft: Draft): Draft => ({
  ...draft,
  filters: {
    ...draft.filters,
    ...(draft.filters.properties && { properties: draft.filters.properties.filter(isComplete) }),
  },
})

/** Something that somebody takes or leaves, shown in place of the editor. */
interface Suggestion {
  before: string
  after: string
  accept: string
  reject: string
  onAccept: () => void
}

function Editor({ teamId, timezone }: { teamId: number; timezone: string }) {
  const { tabs, active, select, change, changeDraft, open, openEmpty, close } = useSqlTabs(teamId)
  const history = useHistory(teamId)
  const { draft } = active
  // Without the list, variables are plain text fields.
  const variables = useQuery(variablesQuery(teamId)).data ?? NO_VARIABLES
  const tables = useQuery({ ...schemaQuery(teamId), select: (answer) => answer.tables }).data
  const [started, setStarted] = useState<Record<string, QuerySpec>>({})
  const [dialog, setDialog] = useState<{ kind: 'save'; candidates: Candidates } | { kind: 'versions' | 'unrun' } | null>(null)
  const [suggestion, setSuggestion] = useState<(Suggestion & { tab: string }) | null>(null)
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null)
  const [cursor, setCursor] = useState(0)
  const [treeWidth, setTreeWidth] = useStored('sql-tree-width', TREE.usual)
  const [hasTree, setHasTree] = useStored('sql-tree', window.matchMedia('(min-width: 768px)').matches)
  // 0: nobody has dragged it yet, and it takes no more than a part of a small window.
  const [editorHeight, setEditorHeight] = useStored('sql-editor-height', 0)
  const editor = useRef<SqlEditorHandle>(null)
  const pane = useRef<HTMLDivElement>(null)
  const output = active.output ?? 'results'
  const review = suggestion?.tab === active.id ? suggestion : null

  useLinks(teamId, active, output, open, openEmpty)

  const spec = started[active.id] ?? null
  const run = useQueryRun<unknown[][]>(teamId, spec)
  const specOf = (sql: string, from: Draft = draft): QuerySpec => ({ query: toQuery({ ...runnable(from), sql }, variables) })
  const start = (sql: string, from: Draft = draft) => {
    if (sql.trim() === '') return
    const next = specOf(sql, from)
    history.add({ sql, at: new Date().toISOString() })
    if (JSON.stringify(next) === JSON.stringify(spec)) run.refresh()
    else setStarted((before) => ({ ...before, [active.id]: next }))
  }
  /** The statement at the cursor, without a `;`. */
  const current = useMemo(() => {
    const range = statementAt(draft.sql, cursor)
    return range ? { ...range, sql: draft.sql.slice(range.from, range.to) } : null
  }, [draft.sql, cursor])
  const ran = spec ? String(spec.query.query) : undefined
  const hasNew = current !== null && JSON.stringify(specOf(current.sql)) !== JSON.stringify(spec)
  const insert = (text: string) => editor.current?.insert(text)
  const remove = (tab: SqlTab) => {
    // So that a tab closed by mistake is not lost.
    history.add({ sql: tab.draft.sql, at: new Date().toISOString() })
    setStarted(({ [tab.id]: _, ...rest }) => rest)
    close(tab.id)
  }

  const client = useQueryClient()
  const { insight } = active
  const shortId = insight?.short_id
  useRecent('insight', shortId ?? '', insight?.name ?? '')
  const saved = useQuery({ ...insightQuery(teamId, shortId ?? ''), enabled: shortId !== undefined }).data
  const loss = shortId === undefined ? null : saved?.import_loss
  const hrefOf = (id: string) => `/project/${teamId}/insights/${id}`
  const refreshInsights = () => client.invalidateQueries({ queryKey: ['insights', teamId] })
  const save = useMutation({
    mutationFn: (tab: SqlTab) => updateInsight(teamId, tab.insight?.short_id ?? '', { query: toInsight({ ...tab.draft, sql: withoutEnd(tab.draft.sql) }, variables) }),
    onSuccess: async (_, tab) => {
      change(tab.id, (now) => ({ ...now, saved: fingerprint(tab.draft) }))
      toast.success('Insight updated')
      await refreshInsights()
    },
    onError: (error) => toast.error('Could not update insight', error.message),
  })
  const describe = async (body: { name?: string; description?: string }) => {
    if (!insight) return
    const next = await updateInsight(teamId, insight.short_id, body)
    change(active.id, (tab) => ({ ...tab, title: next.name || tab.title, insight: { short_id: next.short_id, name: next.name, description: next.description } }))
    await refreshInsights()
  }
  const rename = async (name: string) => {
    if (insight) await describe({ name })
    else change(active.id, (tab) => ({ ...tab, title: name.trim() || tab.title }))
  }
  const statements = useMemo(() => statementsOf(draft.sql), [draft.sql])
  const isEdited = isChanged(active)
  const update = () => {
    if (statements.length > 1) {
      toast.error('An insight has only one query', 'Take the others out, or save the one you want as a new insight.')
      return
    }
    // The end of the text may be a `;`, which a statement does not have.
    const hasRun = current !== null && ran === current.sql && !hasNew && !run.error && !run.isRunning && run.data !== undefined
    if (hasRun) save.mutate(active)
    else setDialog({ kind: 'unrun' })
  }
  const saveNew = () => {
    const { from, to, head } = editor.current?.selection() ?? { from: 0, to: 0, head: 0 }
    const marked = draft.sql.slice(from, to).trim()
    const texts = statements.map((range) => draft.sql.slice(range.from, range.to))
    const at = Math.max(0, statements.findLastIndex((range) => range.from <= head))
    setDialog({ kind: 'save', candidates: marked === '' ? { texts, at, isSelection: false } : { texts: [marked], at: 0, isSelection: true } })
  }
  const suggest = (next: Suggestion) => setSuggestion({ ...next, tab: active.id })
  const discard = () => {
    const before = savedDraft(active)
    if (!before) return
    const reset = () => change(active.id, (tab) => ({ ...tab, draft: before }))
    if (before.sql === draft.sql) reset()
    else suggest({ before: before.sql, after: draft.sql, accept: 'Discard changes', reject: 'Keep editing', onAccept: reset })
  }
  const changeFilters = (filters: Draft['filters']) => {
    changeDraft(active.id, { filters })
    const next = { ...draft, filters }
    // A change is seen at once, but only of a query that somebody has run already.
    if (ran !== undefined && usesFilters(ran) && JSON.stringify(specOf(ran, next)) !== JSON.stringify(spec)) start(ran, next)
  }
  const query = ({ name }: SchemaTable) => open(emptyDraft(`SELECT * FROM ${quoteName(name)} LIMIT 100`))
  const share = () =>
    copyText(`${window.location.origin}/project/${teamId}/sql#${writeAddress(addressOf(active, output))}`).then(
      () => toast.success('Link copied', 'Whoever opens it needs access to this project.'),
      () => toast.error('Could not copy'),
    )

  const codes = variables.map(({ code_name }) => code_name)
  const { problem, status } = useValidation(teamId, draft, current, variables)
  const helpFor = (word: string): Help | null => {
    const table = tables?.find(({ name }) => name === word)
    if (!table) return null
    return { title: table.name, about: table.about, rows: table.columns.slice(0, 15).map(({ name, type }) => ({ name, type })), more: Math.max(0, table.columns.length - 15) }
  }
  const dragTree = startResize(({ x }) => {
    const width = x - (pane.current?.getBoundingClientRect().x ?? 0)
    setHasTree(width > TREE.closes)
    if (width > TREE.closes) setTreeWidth(Math.min(TREE.most, Math.max(TREE.least, width)))
  })
  const editorPane = useRef<HTMLDivElement>(null)
  const setHeight = (height: number) => setEditorHeight(Math.round(Math.max(EDITOR.least, Math.min(height, window.innerHeight * 0.8))))

  return (
    // It takes the whole window beside the navigation, over the margins of other pages.
    <div className="-mx-4 -my-4 flex h-[calc(100dvh-3rem)] min-h-[34rem] flex-col md:-mx-6 md:-my-5 md:h-dvh">
      <div className="shrink-0 px-4 pt-3 md:px-6">
        <SceneHeader
          name={active.title}
          onRename={rename}
          canEdit
          {...(insight && { description: insight.description ?? saved?.description ?? '', onDescribe: (description: string) => describe({ description }) })}
          actions={
            insight ? (
              <>
                <StarButton type="insight" ref={insight.short_id} name={insight.name} href={hrefOf(insight.short_id)} />
                {isEdited && <span className="rounded-sm bg-warning-soft px-1.5 text-xs text-warning">Edited</span>}
                <Button size="sm" icon={<HistoryIcon size={14} aria-hidden />} onClick={() => setDialog({ kind: 'versions' })}>
                  History
                </Button>
                {isEdited && (
                  <Button size="sm" onClick={discard}>
                    Discard changes
                  </Button>
                )}
                <Button size="sm" variant="primary" disabled={draft.sql.trim() === '' || !isEdited} loading={save.isPending} onClick={update}>
                  Update insight
                </Button>
                <SaveAs label="More ways to save" isNew={false} onInsight={saveNew} disabled={statements.length === 0} />
                <IconButton size="sm" label="Stop editing insight" icon={<X size={14} aria-hidden />} onClick={() => change(active.id, (tab) => withoutInsight(tab, tabs))} />
              </>
            ) : (
              <SaveAs label="Save as" isNew onInsight={saveNew} disabled={statements.length === 0} />
            )
          }
        />
        {insight && (
          <ScenePanel>
            <ScenePanelSection title="Project">
              <FolderOf type="insight" ref={insight.short_id} name={insight.name} href={hrefOf(insight.short_id)} />
            </ScenePanelSection>
          </ScenePanel>
        )}
        <LossBanner loss={loss} />
        <TabBar tabs={tabs} active={active.id} onSelect={select} onClose={remove} />
      </div>
      <div ref={pane} className="relative flex min-h-0 flex-1 border-t border-line">
        {hasTree && (
          <>
            <Side teamId={teamId} width={treeWidth} onClose={() => setHasTree(false)} onPick={insert} onQuery={query} history={history} onOpen={(sql) => open(emptyDraft(sql))} />
            <Edge
              label="Width of the panel with tables"
              isUpright
              value={treeWidth}
              least={TREE.least}
              most={TREE.most}
              onPointerDown={dragTree}
              onStep={(by) => setTreeWidth(Math.min(TREE.most, Math.max(TREE.least, treeWidth + by)))}
            />
          </>
        )}
        <div className="flex min-w-0 flex-1 flex-col">
          <div role="toolbar" aria-label="Query" className="flex min-h-10 shrink-0 items-center gap-1 overflow-x-auto border-b border-line bg-surface px-2">
            {!hasTree && <IconButton size="sm" label="Expand database schema panel" icon={<PanelLeftOpen size={14} aria-hidden />} onClick={() => setHasTree(true)} />}
            <RunButton isRunning={run.isRunning} hasNew={hasNew} disabled={current === null || review !== null} onCancel={run.cancel} onRun={() => editor.current?.run()} onInner={() => editor.current?.runInner()} />
            <IconButton size="sm" label="New query" icon={<Plus size={14} aria-hidden />} onClick={() => open(emptyDraft())} />
            <span aria-hidden className="mx-1 h-5 w-px bg-line" />
            <VariablesMenu
              teamId={teamId}
              draft={draft}
              variables={variables}
              onChange={(values) => changeDraft(active.id, { values })}
              onInsert={insert}
              onRemove={(code) => changeDraft(active.id, { sql: withoutVariable(draft.sql, code) })}
              onRun={() => editor.current?.run()}
            />
            <FiltersMenu teamId={teamId} sql={draft.sql} filters={draft.filters} onChange={changeFilters} onInsert={insert} />
          </div>
          <div ref={editorPane} className="flex shrink-0 flex-col bg-surface" style={{ height: editorHeight || EDITOR.usual, ...(editorHeight === 0 && { maxHeight: '35%' }), minHeight: EDITOR.least }}>
            {review ? (
              <Review before={review.before} after={review.after}>
                <Button
                  size="sm"
                  onClick={() => setSuggestion(null)}
                >
                  {review.reject}
                </Button>
                <Button
                  size="sm"
                  variant="primary"
                  onClick={() => {
                    setSuggestion(null)
                    review.onAccept()
                  }}
                >
                  {review.accept}
                </Button>
              </Review>
            ) : (
              <>
                <div className="min-h-0 flex-1">
                  <SqlEditor
                    // Each tab has its own steps to undo.
                    key={active.id}
                    ref={editor}
                    value={draft.sql}
                    onChange={(sql) => changeDraft(active.id, { sql })}
                    onRun={({ from, to }) => start(draft.sql.slice(from, to))}
                    onCursor={setCursor}
                    complete={(context) => complete(teamId, codes, context)}
                    help={helpFor}
                    problem={problem}
                    onFormatFailed={() => toast.error('Could not format this query', 'It has something in it that would not stay the same.')}
                    onMenu={setMenu}
                  />
                </div>
                <StatusLine sql={draft.sql} status={status} onShow={(from, to) => editor.current?.select(from, to)} />
              </>
            )}
          </div>
          <Edge
            label="Height of the editor"
            isUpright={false}
            value={editorHeight || EDITOR.usual}
            least={EDITOR.least}
            most={Math.round(window.innerHeight * 0.8)}
            onPointerDown={startResize(({ y }) => setHeight(y - (editorPane.current?.getBoundingClientRect().y ?? 0)))}
            onStep={(by) => setHeight((editorPane.current?.clientHeight ?? EDITOR.usual) + by)}
          />
          <div className="px-3 empty:hidden">
            <RatesNote teamId={teamId} query={draft.sql} />
          </div>
          <Results
            caution={loss ? LOSS_TEXT : null}
            key={`results ${active.id}`}
            run={run}
            teamId={teamId}
            query={spec?.query}
            title={active.title}
            timezone={timezone}
            display={draft.display}
            chart={draft.chart}
            base={draft.base}
            tab={output}
            onTab={(tab) => change(active.id, (now) => ({ ...now, output: tab }))}
            onDisplay={(display) => changeDraft(active.id, { display })}
            onChart={(chart) => changeDraft(active.id, { chart })}
            onShare={() => void share()}
          />
        </div>
      </div>
      {tabs.map(({ id }) => {
        const one = started[id]
        return one && <KeepRunning key={id} teamId={teamId} spec={one} onEnd={history.add} />
      })}
      <EditorMenu place={menu} onClose={() => setMenu(null)} editor={editor} />
      {dialog?.kind === 'save' && (
        <SaveDialog
          teamId={teamId}
          timezone={timezone}
          tab={active}
          copyOf={shortId === undefined ? undefined : saved?.id}
          variables={variables}
          candidates={dialog.candidates}
          answer={run.isOutdated || run.error ? undefined : run.data}
          ran={ran}
          onClose={() => setDialog(null)}
          onSaved={(made, sql) => {
            // With other statements beside it, the text goes on as it was.
            if (dialog.candidates.texts.length === 1 && !dialog.candidates.isSelection && sql === current?.sql) {
              change(active.id, ({ dashboard: _, ...tab }) => ({ ...tab, title: made.name, insight: made, saved: fingerprint(active.draft) }))
            }
            setDialog(null)
          }}
        />
      )}
      {dialog?.kind === 'versions' && shortId !== undefined && (
        <Versions
          teamId={teamId}
          shortId={shortId}
          onClose={() => setDialog(null)}
          onRestore={(sql) => suggest({ before: draft.sql, after: sql, accept: 'Accept', reject: 'Reject', onAccept: () => changeDraft(active.id, { sql }) })}
        />
      )}
      {dialog?.kind === 'unrun' && (
        <Dialog open onOpenChange={(isOpen) => !isOpen && setDialog(null)} size="sm" title="Save query without running">
          <p className="mb-4">The query you’re saving has not been run successfully. Results may be from a different query.</p>
          <DialogActions>
            <Button
              onClick={() => {
                setDialog(null)
                if (current) start(current.sql)
              }}
            >
              Run latest
            </Button>
            <Button
              onClick={() => {
                setDialog(null)
                suggest({ before: savedDraft(active)?.sql ?? '', after: draft.sql, accept: 'Save anyway', reject: 'Keep editing', onAccept: () => save.mutate(active) })
              }}
            >
              Show diff
            </Button>
            <Button
              variant="primary"
              onClick={() => {
                setDialog(null)
                save.mutate(active)
              }}
            >
              Save anyway
            </Button>
          </DialogActions>
        </Dialog>
      )}
    </div>
  )
}

const addressOf = ({ draft, insight }: SqlTab, output_tab: OutputTab): Address => ({
  q: draft.sql,
  output_tab,
  ...(insight && { insight: insight.short_id }),
  ...(usesFilters(draft.sql) && { filters: draft.filters }),
})

/** Opens what an address asks for in a tab, and keeps the address the same as the tab. */
function useLinks(teamId: number, active: SqlTab, output: OutputTab, open: ReturnType<typeof useSqlTabs>['open'], openEmpty: () => void) {
  const { q, insight, dashboard, name, new: isNew } = route.useSearch()
  const isGone = useRef(false)
  useEffect(() => {
    isGone.current = false
    return () => {
      isGone.current = true
    }
  }, [])
  const show = ({ q: sql, insight: shortId, filters, output_tab }: Address, more: Partial<SqlTab> = {}) => {
    const changed = { ...(sql !== undefined && { sql }), ...(filters && { filters }) }
    const put = (draft: Draft, about: Partial<SqlTab>) => open({ ...draft, ...changed }, { ...more, ...about, ...(output_tab && { output: output_tab }) })
    if (shortId === undefined) {
      if (sql !== undefined || more.dashboard !== undefined) put(emptyDraft(), {})
      return
    }
    getInsight(teamId, shortId)
      .then(({ short_id, name: known, description, query }) => {
        if (isGone.current) return
        const draft = fromInsight(query)
        if (!draft) throw new Error('This insight is not made with SQL.')
        const title = known || 'Insight without a name'
        put(draft, { title, insight: { short_id, name: title, description }, saved: fingerprint(draft) })
      })
      .catch((error: Error) => {
        if (!isGone.current) toast.error('Could not open the insight', error.message)
      })
  }
  useAddress(teamId, addressOf(active, output), (address) => show(address))
  const latest = useRef(show)
  useEffect(() => {
    latest.current = show
  })
  useEffect(() => {
    if (q === undefined && insight === undefined && dashboard === undefined) {
      // The address is without it a moment later, so that the next link opens one again.
      if (isNew) openEmpty()
      return
    }
    latest.current({ ...(q !== undefined && { q }), ...(insight !== undefined && { insight }) }, { ...(dashboard !== undefined && { dashboard }), ...(name !== undefined && { title: name }) })
  }, [q, insight, dashboard, name, isNew, openEmpty])
}

interface SideProps {
  teamId: number
  width: number
  onClose: () => void
  onPick: (text: string) => void
  onQuery: (table: SchemaTable) => void
  history: ReturnType<typeof useHistory>
  onOpen: (sql: string) => void
}

/** Tables, and what was run before. On a phone it lies over the editor. */
function Side({ teamId, width, onClose, onPick, onQuery, history, onOpen }: SideProps) {
  const [tab, setTab] = useState<'tables' | 'history'>('tables')
  const button = (value: typeof tab, label: string) => (
    <button type="button" aria-pressed={tab === value} onClick={() => setTab(value)} className={cx('h-7 rounded-sm px-2 font-medium', tab === value ? 'bg-sunken text-text' : 'text-muted hover:text-text')}>
      {label}
    </button>
  )
  return (
    <aside aria-label="Tables and history" style={{ width }} className="flex min-h-0 max-w-[85vw] shrink-0 flex-col bg-surface max-md:absolute max-md:inset-y-0 max-md:left-0 max-md:z-20 max-md:border-r max-md:border-line max-md:shadow-popup">
      <div className="flex min-h-10 shrink-0 items-center gap-1 px-2">
        {button('tables', 'Tables')}
        {button('history', 'Past runs')}
        <span className="ml-auto">
          <IconButton size="sm" label="Collapse panel" icon={<PanelLeftClose size={14} aria-hidden />} onClick={onClose} />
        </span>
      </div>
      {tab === 'tables' ? (
        <SchemaBrowser teamId={teamId} onPick={onPick} onQuery={onQuery} />
      ) : (
        <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-2">
          <History entries={history.entries} onOpen={onOpen} onClear={history.clear} />
        </div>
      )}
    </aside>
  )
}

interface EdgeProps {
  label: string
  /** Between left and right. */
  isUpright: boolean
  value: number
  least: number
  most: number
  onPointerDown: (event: PointerEvent<HTMLElement>) => void
  /** With the arrow keys, in pixels. */
  onStep: (by: number) => void
}

/** The edge between two parts of the page, which can be dragged. */
function Edge({ label, isUpright, value, least, most, onPointerDown, onStep }: EdgeProps) {
  const [less, more] = isUpright ? ['ArrowLeft', 'ArrowRight'] : ['ArrowUp', 'ArrowDown']
  return (
    <div
      role="separator"
      tabIndex={0}
      aria-label={label}
      aria-orientation={isUpright ? 'vertical' : 'horizontal'}
      aria-valuenow={value}
      aria-valuemin={least}
      aria-valuemax={most}
      onPointerDown={onPointerDown}
      onKeyDown={({ key }) => {
        if (key === less) onStep(-20)
        else if (key === more) onStep(20)
      }}
      className={cx('shrink-0 touch-none hover:bg-accent focus-visible:bg-accent', isUpright ? 'w-1 cursor-col-resize border-r border-line max-md:hidden' : 'h-1 cursor-row-resize border-b border-line')}
    />
  )
}

interface RunButtonProps {
  isRunning: boolean
  /** The text at the cursor is not what gave the result. */
  hasNew: boolean
  disabled: boolean
  onRun: () => void
  onInner: () => void
  onCancel: () => void
}

function RunButton({ isRunning, hasNew, disabled, onRun, onInner, onCancel }: RunButtonProps) {
  if (isRunning) {
    return (
      <Button size="sm" icon={<Square size={12} className="text-danger" aria-hidden />} onClick={onCancel}>
        Cancel
      </Button>
    )
  }
  return (
    <span className="flex items-center">
      <Button size="sm" title={hasNew ? 'New changes to run' : 'No changes to run'} disabled={disabled} icon={<Play size={14} className={cx(hasNew && 'text-success')} aria-hidden />} onClick={onRun}>
        Run
      </Button>
      <Menu trigger={<IconButton size="sm" label="Ways to run" disabled={disabled} icon={<ChevronDown size={14} aria-hidden />} />}>
        <MenuItem onSelect={onRun}>
          <Named keys="Ctrl ↵">Run query at cursor</Named>
        </MenuItem>
        <MenuItem onSelect={onInner}>
          <Named keys="Ctrl ⇧ ↵">Run innermost subquery at cursor</Named>
        </MenuItem>
      </Menu>
    </span>
  )
}

function Named({ keys, children }: { keys: string; children: ReactNode }) {
  return (
    <span className="flex flex-1 items-center justify-between gap-4">
      {children} <Kbd>{keys}</Kbd>
    </span>
  )
}

function SaveAs({ label, isNew, disabled, onInsight }: { label: string; isNew: boolean; disabled: boolean; onInsight: () => void }) {
  return (
    <Menu
      align="end"
      trigger={
        isNew ? (
          <Button size="sm" variant="primary" disabled={disabled}>
            {label}
            <ChevronDown size={14} aria-hidden />
          </Button>
        ) : (
          <IconButton size="sm" variant="primary" label={label} disabled={disabled} icon={<ChevronDown size={14} aria-hidden />} />
        )
      }
    >
      <MenuItem icon={<Save size={14} aria-hidden />} onSelect={onInsight}>
        {isNew ? 'Insight' : 'Save as new insight'}
      </MenuItem>
    </Menu>
  )
}

/** The query of a tab goes on while another tab is open, and ends in the history. */
function KeepRunning({ teamId, spec, onEnd }: { teamId: number; spec: QuerySpec; onEnd: (entry: PastQuery) => void }) {
  const { data, error, isRunning, isOutdated } = useQueryRun<unknown[][]>(teamId, spec)
  const sql = String(spec.query.query)
  const rows = data?.results.length
  const outcome = isRunning || isOutdated ? null : error ? 'failed' : rows === undefined ? null : 'done'
  useEffect(() => {
    if (outcome) onEnd({ sql, at: new Date().toISOString(), outcome, ...(outcome === 'done' && rows !== undefined && { rows }) })
  }, [outcome, rows, sql, onEnd])
  return null
}

type Status = { kind: 'none' | 'checking' | 'good' } | { kind: 'bad'; problem: Problem }

/** Checks the statement at the cursor a moment after the last letter, without running it. */
function useValidation(teamId: number, draft: Draft, current: { sql: string; from: number } | null, variables: readonly Variable[]) {
  const { sql = '', from = 0 } = current ?? {}
  const node = useMemo(() => {
    const { query, filters, variables: used } = toQuery({ ...runnable(draft), sql }, variables)
    return JSON.stringify({ query, filters, variables: used })
  }, [draft, sql, variables])
  const settled = useSettled(node, 400)
  const body = useMemo(() => JSON.parse(settled) as Parameters<typeof validationQuery>[1], [settled])
  const { data } = useQuery(validationQuery(teamId, body))
  const [found] = data?.errors ?? []
  // The places are those in the statement, which may not be the first one. Both 0 is all of it.
  const first = found && found.end > 0 ? { ...found, start: found.start + from, end: found.end + from } : found
  let status: Status = { kind: 'checking' }
  if (sql.trim() === '') status = { kind: 'none' }
  else if (settled === node && data) status = first ? { kind: 'bad', problem: first } : { kind: 'good' }
  const message = first && [first.message, first.suggestion].filter(Boolean).join(' ')
  const problem = status.kind === 'bad' && first && message ? { from: first.start, to: first.end, message } : null
  return { problem, status }
}

interface StatusLineProps {
  sql: string
  status: Status
  onShow: (start: number, end: number) => void
}

function StatusLine({ sql, status, onShow }: StatusLineProps) {
  if (status.kind === 'bad') {
    const { message, suggestion, start, end } = status.problem
    const before = sql.slice(0, start).split('\n')
    return (
      <div role="status" className="flex max-h-16 min-h-7 shrink-0 items-start gap-1.5 overflow-y-auto border-t border-line px-3 py-1 text-xs text-danger">
        <CircleAlert size={14} className="mt-px shrink-0" aria-hidden />
        <span className="min-w-0 wrap-anywhere">
          {end > 0 && (
            <>
              <button type="button" onClick={() => onShow(start, end)} className="rounded-sm font-medium underline">
                Line {before.length}, column {(before.at(-1)?.length ?? 0) + 1}
              </button>
              {': '}
            </>
          )}
          {message} {suggestion}
        </span>
      </div>
    )
  }
  return (
    <div className="flex min-h-7 shrink-0 items-center gap-1.5 border-t border-line px-3 text-xs text-muted">
      {status.kind === 'good' && (
        <>
          <CircleCheck size={14} className="text-success" aria-hidden /> No mistakes found.
        </>
      )}
    </div>
  )
}
