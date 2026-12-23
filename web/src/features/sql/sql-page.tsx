import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { CircleAlert, CircleCheck, Ellipsis, Filter, Link2, PanelLeft, Pencil, Play, Save, Square, Variable as VariableIcon } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { type QuerySpec, useQueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { CodeEditor, type EditorHandle } from '@/components/code-editor'
import { DateRangePicker } from '@/components/date-range-picker'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { Kbd, PageHeader } from '@/components/page'
import { isComplete, PropertyFilterEditor } from '@/components/property-filter'
import { Switch } from '@/components/switch'
import { Tabs } from '@/components/tabs'
import { toast } from '@/components/toast'
import { insightQuery } from '@/features/insights/api'
import { LOSS_TEXT, LossBanner } from '@/features/insights/loss'
import { copyText } from '@/lib/clipboard'
import { useSettled } from '@/lib/use-settled'

import { complete, createInsight, getInsight, type Problem, updateInsight, validationQuery, type Variable, variablesQuery } from './api'
import { History } from './history'
import { type Draft, emptyDraft, fromInsight, toInsight, toQuery, usesFilters } from './node'
import { Results } from './results'
import { RatesNote } from './rates-note'
import { SchemaBrowser } from './schema-browser'
import { fingerprint, isChanged, type PastQuery, type SqlTab, useHistory, useSqlTabs } from './store'
import { TabBar } from './tab-bar'
import { NewVariableDialog, VariableInputs } from './variables'

const route = getRouteApi('/signed-in/project/$teamId/sql')
const NO_VARIABLES: Variable[] = []

export function SqlPage() {
  const { team } = useCurrentProject()
  // Another project has other tabs.
  return <Editor key={team.id} teamId={team.id} timezone={team.timezone} />
}

/** Unfinished filters stay in the editor and out of the query. */
const runnable = (draft: Draft): Draft => ({
  ...draft,
  filters: {
    ...draft.filters,
    ...(draft.filters.properties && { properties: draft.filters.properties.filter(isComplete) }),
  },
})

function Editor({ teamId, timezone }: { teamId: number; timezone: string }) {
  const { tabs, active, select, change, changeDraft, open, close } = useSqlTabs(teamId)
  const history = useHistory(teamId)
  const { draft } = active
  // Without the list, variables are plain text fields.
  const variables = useQuery(variablesQuery(teamId)).data ?? NO_VARIABLES
  const [started, setStarted] = useState<Record<string, QuerySpec>>({})
  const [dialog, setDialog] = useState<'save' | 'rename' | 'variable' | null>(null)
  const [side, setSide] = useState<'schema' | 'history'>('schema')
  const [hasSide, setHasSide] = useState(() => window.matchMedia('(min-width: 1024px)').matches)
  const editor = useRef<EditorHandle>(null)
  useAddress(teamId, open)

  const run = useQueryRun<unknown[][]>(teamId, started[active.id] ?? null)
  const start = () => {
    if (draft.sql.trim() === '') return
    const spec: QuerySpec = { query: toQuery(runnable(draft), variables) }
    history.add({ sql: draft.sql, at: new Date().toISOString() })
    if (JSON.stringify(spec) === JSON.stringify(started[active.id])) run.refresh()
    else setStarted((before) => ({ ...before, [active.id]: spec }))
  }
  const insert = (text: string) => editor.current?.insert(text)
  const remove = (tab: SqlTab) => {
    // So that a tab closed by mistake is not lost.
    history.add({ sql: tab.draft.sql, at: new Date().toISOString() })
    setStarted(({ [tab.id]: _, ...rest }) => rest)
    close(tab.id)
  }

  const client = useQueryClient()
  const shortId = active.insight?.short_id
  const saved = useQuery({ ...insightQuery(teamId, shortId ?? ''), enabled: shortId !== undefined }).data
  const loss = shortId === undefined ? null : saved?.import_loss
  const save = useMutation({
    mutationFn: (tab: SqlTab) => updateInsight(teamId, tab.insight?.short_id ?? '', { query: toInsight(tab.draft, variables) }),
    onSuccess: async (_, tab) => {
      change(tab.id, (now) => ({ ...now, saved: fingerprint(tab.draft) }))
      toast.success('Insight saved')
      await client.invalidateQueries({ queryKey: ['insights', teamId] })
    },
    onError: (error) => toast.error('Could not save', error.message),
  })

  const codes = variables.map(({ code_name }) => code_name)
  const { problem, status } = useValidation(teamId, draft, variables)
  return (
    <>
      <PageHeader
        title="SQL"
        actions={
          <>
            <Button icon={<PanelLeft size={14} aria-hidden />} aria-expanded={hasSide} onClick={() => setHasSide(!hasSide)}>
              Tables and history
            </Button>
            <Button
              icon={<Save size={14} aria-hidden />}
              disabled={draft.sql.trim() === '' || (active.insight !== undefined && !isChanged(active))}
              loading={save.isPending}
              onClick={() => (active.insight ? save.mutate(active) : setDialog('save'))}
            >
              {active.insight ? 'Save' : 'Save as insight'}
            </Button>
            <Menu align="end" trigger={<IconButton label="More" icon={<Ellipsis size={16} aria-hidden />} />}>
              <MenuItem icon={<Pencil size={14} aria-hidden />} onSelect={() => setDialog('rename')}>
                Rename tab
              </MenuItem>
              {active.insight && (
                <MenuItem icon={<Save size={14} aria-hidden />} onSelect={() => setDialog('save')}>
                  Save as new insight
                </MenuItem>
              )}
              <MenuItem icon={<Link2 size={14} aria-hidden />} disabled={draft.sql.trim() === ''} onSelect={() => copyLink(teamId, draft.sql)}>
                Copy link to this text
              </MenuItem>
              <MenuSeparator />
              <MenuItem icon={<Filter size={14} aria-hidden />} onSelect={() => insert('{filters}')}>
                Insert filters
              </MenuItem>
              <MenuItem icon={<VariableIcon size={14} aria-hidden />} onSelect={() => setDialog('variable')}>
                New variable
              </MenuItem>
            </Menu>
            {run.isRunning ? (
              <Button variant="primary" icon={<Square size={12} aria-hidden />} onClick={run.cancel}>
                Stop
              </Button>
            ) : (
              <Button variant="primary" icon={<Play size={14} aria-hidden />} disabled={draft.sql.trim() === ''} onClick={start}>
                Run
              </Button>
            )}
          </>
        }
      />
      <TabBar
        tabs={tabs}
        active={active.id}
        onSelect={select}
        onClose={remove}
        onAdd={() => open(emptyDraft())}
      />
      <div className="flex flex-col gap-4 lg:flex-row lg:items-start">
        {hasSide && (
          <aside aria-label="Tables and history" className="max-h-96 min-w-0 overflow-y-auto rounded-lg border border-line bg-surface p-3 lg:max-h-[calc(100dvh-12rem)] lg:w-72 lg:shrink-0">
            <Tabs
              label="Tables and history"
              value={side}
              onChange={setSide}
              tabs={[
                { value: 'schema', label: 'Tables', content: <SchemaBrowser teamId={teamId} onPick={insert} /> },
                {
                  value: 'history',
                  label: 'History',
                  content: <History entries={history.entries} onOpen={(sql) => open(emptyDraft(sql))} onClear={history.clear} />,
                },
              ]}
            />
          </aside>
        )}
        <div className="flex min-w-0 flex-1 flex-col gap-3">
          <CodeEditor
            // Each tab has its own steps to undo.
            key={active.id}
            ref={editor}
            label="SQL"
            height="min(40dvh, 20rem)"
            placeholder="Such as: SELECT event, count() FROM events WHERE timestamp > now() - INTERVAL 7 DAY GROUP BY event"
            value={draft.sql}
            onChange={(sql) => changeDraft(active.id, { sql })}
            onSubmit={start}
            complete={(context) => complete(teamId, codes, context)}
            problem={problem}
          />
          <StatusLine sql={draft.sql} status={status} onShow={(start, end) => editor.current?.select(start, end)} />
          <RatesNote teamId={teamId} query={draft.sql} />
          <VariableInputs draft={draft} variables={variables} onChange={(values) => changeDraft(active.id, { values })} onSubmit={start} />
          {usesFilters(draft.sql) && (
            <Filters teamId={teamId} filters={draft.filters} onChange={(filters) => changeDraft(active.id, { filters })} />
          )}
          <LossBanner loss={loss} />
          <Results
            caution={loss ? LOSS_TEXT : null}
            key={`results ${active.id}`}
            run={run}
            teamId={teamId}
            query={started[active.id]?.query}
            title={active.title}
            timezone={timezone}
            display={draft.display}
            chart={draft.chart}
            base={draft.base}
            onDisplay={(display) => changeDraft(active.id, { display })}
            onChart={(chart) => changeDraft(active.id, { chart })}
          />
        </div>
      </div>
      {tabs.map(({ id }) => {
        const spec = started[id]
        return spec && <KeepRunning key={id} teamId={teamId} spec={spec} onEnd={history.add} />
      })}
      {dialog === 'save' && (
        <SaveDialog
          teamId={teamId}
          tab={active}
          copyOf={shortId === undefined ? undefined : saved?.id}
          variables={variables}
          onClose={() => setDialog(null)}
          onSaved={(insight) => {
            change(active.id, (tab) => ({ ...tab, title: insight.name, insight, saved: fingerprint(active.draft) }))
            setDialog(null)
          }}
        />
      )}
      {dialog === 'rename' && (
        <Dialog open onOpenChange={(isOpen) => !isOpen && setDialog(null)} title="Rename tab" size="sm">
          <Form<{ title: string }>
            onSubmit={({ title }) => {
              change(active.id, (tab) => ({ ...tab, title: title.trim() || tab.title }))
              setDialog(null)
            }}
          >
            <TextField label="Name" name="title" defaultValue={active.title} required maxLength={100} />
            <DialogActions>
              <Button type="submit" variant="primary">
                Rename
              </Button>
            </DialogActions>
          </Form>
        </Dialog>
      )}
      {dialog === 'variable' && (
        <NewVariableDialog
          teamId={teamId}
          onClose={() => setDialog(null)}
          onCreated={({ code_name }) => {
            setDialog(null)
            insert(`{variables.${code_name}}`)
          }}
        />
      )}
    </>
  )
}

/** Opens what the address asks for in a tab. It is never run by itself: a link can come from anyone. */
function useAddress(teamId: number, open: ReturnType<typeof useSqlTabs>['open']) {
  const { q, insight } = route.useSearch()
  const navigate = route.useNavigate()
  useEffect(() => {
    if (q === undefined && insight === undefined) return
    if (q !== undefined) open(emptyDraft(q))
    let isCurrent = true
    const done = () => void navigate({ search: {}, replace: true })
    if (insight === undefined) {
      done()
      return
    }
    getInsight(teamId, insight)
      .then(({ short_id, name, query }) => {
        if (!isCurrent) return
        const draft = fromInsight(query)
        if (!draft) throw new Error('This insight is not made with SQL.')
        const title = name || 'Insight without a name'
        open(draft, { title, insight: { short_id, name: title }, saved: fingerprint(draft) })
      })
      .catch((error: Error) => isCurrent && toast.error('Could not open the insight', error.message))
      .finally(() => isCurrent && done())
    return () => {
      isCurrent = false
    }
  }, [q, insight, teamId, open, navigate])
}

function copyLink(teamId: number, sql: string) {
  const url = new URL(`/project/${teamId}/sql`, window.location.origin)
  url.searchParams.set('q', sql)
  if (url.href.length > 8000) {
    toast.error('This text is too long for a link', 'Save it as an insight to share it.')
    return
  }
  copyText(url.href).then(
    () => toast.success('Link copied', 'Whoever opens it needs access to this project.'),
    () => toast.error('Could not copy'),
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

/** Checks the text a moment after the last letter, without running it. */
function useValidation(teamId: number, draft: Draft, variables: readonly Variable[]) {
  const node = useMemo(() => {
    const { query, filters, variables: used } = toQuery(runnable(draft), variables)
    return JSON.stringify({ query, filters, variables: used })
  }, [draft, variables])
  const settled = useSettled(node, 400)
  const body = useMemo(() => JSON.parse(settled) as Parameters<typeof validationQuery>[1], [settled])
  const { data } = useQuery(validationQuery(teamId, body))
  const isCurrent = settled === node
  const [first] = data?.errors ?? []
  let status: Status = { kind: 'checking' }
  if (draft.sql.trim() === '') status = { kind: 'none' }
  else if (isCurrent && data) status = first ? { kind: 'bad', problem: first } : { kind: 'good' }
  const message = first && [first.message, first.suggestion].filter(Boolean).join(' ')
  const problem = status.kind === 'bad' && first && message ? { start: first.start, end: first.end, message } : null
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
      <div role="status" className="flex min-h-6 items-start gap-1.5 text-danger">
        <CircleAlert size={14} className="mt-0.5 shrink-0" aria-hidden />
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
    <div className="flex min-h-6 flex-wrap items-center gap-1.5 text-xs text-muted">
      {status.kind === 'good' && (
        <>
          <CircleCheck size={14} className="text-success" aria-hidden /> No mistakes found.
        </>
      )}
      <span className="ml-auto max-sm:hidden">
        <Kbd>Ctrl</Kbd> or <Kbd>⌘</Kbd> <Kbd>Enter</Kbd> to run
      </span>
    </div>
  )
}

interface FiltersProps {
  teamId: number
  filters: Draft['filters']
  onChange: (filters: Draft['filters']) => void
}

/** What stands for `{filters}`. */
function Filters({ teamId, filters, onChange }: FiltersProps) {
  return (
    <section aria-label="Filters" className="flex flex-col items-start gap-3 rounded-lg border border-line bg-surface p-3">
      <div className="flex flex-wrap items-center gap-4">
        <DateRangePicker
          value={filters.dateRange ?? { date_from: 'all', date_to: null }}
          onChange={(dateRange) => onChange({ ...filters, dateRange })}
        />
        <Switch
          label="Leave out internal and test users"
          checked={filters.filterTestAccounts ?? false}
          onChange={(filterTestAccounts) => onChange({ ...filters, filterTestAccounts })}
        />
      </div>
      <PropertyFilterEditor
        teamId={teamId}
        filters={filters.properties ?? []}
        onChange={(properties) => onChange({ ...filters, properties })}
      />
    </section>
  )
}

interface SaveDialogProps {
  teamId: number
  tab: SqlTab
  /** Id of the insight that it was opened from. */
  copyOf: number | undefined
  variables: readonly Variable[]
  onClose: () => void
  onSaved: (insight: { short_id: string; name: string }) => void
}

function SaveDialog({ teamId, tab, copyOf, variables, onClose, onSaved }: SaveDialogProps) {
  const client = useQueryClient()
  const save = useMutation({
    mutationFn: (body: { name: string; description: string }) =>
      createInsight(teamId, { ...body, query: toInsight(tab.draft, variables), ...(copyOf !== undefined && { copy_of: copyOf }) }),
    onSuccess: async ({ short_id, name }) => {
      toast.success('Insight saved', 'It is in the list of insights.')
      onSaved({ short_id, name })
      await client.invalidateQueries({ queryKey: ['insights', teamId] })
    },
  })
  return (
    <Dialog open onOpenChange={(isOpen) => !isOpen && onClose()} title="Save as insight" description="Then it can be on dashboards, and everyone in the project sees it.">
      <Form<{ name: string; description?: string }>
        error={save.error}
        onSubmit={({ name, description = '' }) => save.mutate({ name: name.trim(), description })}
      >
        <TextField label="Name" name="name" required maxLength={400} defaultValue={/^Query \d+$/.test(tab.title) ? '' : tab.title} />
        <Field label="Description" name="description">
          <TextArea rows={2} />
        </Field>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={save.isPending}>
            Save
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
