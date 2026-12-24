import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link, linkOptions } from '@tanstack/react-router'
import { Archive, Copy, Ellipsis, GitCompare, MessageSquareCode, Plus, X } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useQueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { StarButton, useRecent } from '@/app/star'
import { TimeSeriesChart, type TrendResult } from '@/charts'
import { AppLink } from '@/components/app-link'
import { BackLink } from '@/components/back-link'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Menu, MenuItem } from '@/components/menu'
import { Panel } from '@/components/page'
import { QueryView } from '@/components/query-view'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { newInsightLink } from '@/features/insights/links'
import { PersonName } from '@/features/persons/person-card'
import { cx } from '@/lib/cx'
import { useShortcut } from '@/lib/shortcuts'

import { archiveWithUndo, type Prompt, type PromptDetail, promptQuery, publishPrompt, removePromptLabel, setPromptLabel, type Trace, useAiList } from './api'
import { formatCost, formatSeconds } from './format'
import { trend } from './insights'
import { asText, authorName, Diff, DuplicatePrompt } from './prompt-parts'
import type { PromptSearch } from './routes'

const route = getRouteApi('/signed-in/project/$teamId/ai/prompts/$name')

const configText = ({ config }: Prompt) => (config ? JSON.stringify(config, null, 2) : '')

export function PromptPage() {
  const { team } = useCurrentProject()
  const { name } = route.useParams()
  const { version, tab = 'overview', compare } = route.useSearch()
  const navigate = route.useNavigate()
  const queryClient = useQueryClient()
  const detail = useQuery(promptQuery(team.id, name))
  const [archiving, setArchiving] = useState(false)
  const [copying, setCopying] = useState(false)
  /** The version that a new one starts with. */
  const [editing, setEditing] = useState<Prompt | null>(null)
  const { data } = detail
  useRecent('prompt', name, data ? name : '')
  const change = (next: PromptSearch) => void navigate({ search: (before) => ({ ...before, ...next }), replace: true })
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['ai-prompts', team.id] })
  const archive = useMutation({
    mutationFn: () => archiveWithUndo(team.id, name),
    onSuccess: async (undo) => {
      await navigate({ to: '/project/$teamId/ai/prompts', params: { teamId: team.id }, search: {}, ignoreBlocker: true })
      await refresh()
      toast.undo('Prompt archived', () => undo().finally(refresh))
    },
  })
  const shown = data?.versions.find((one) => one.version === version) ?? data?.prompt
  const latest = data?.prompt
  useShortcut('e', 'New version', () => shown && setEditing(shown), { enabled: shown !== undefined && editing === null, group: 'Prompt' })

  return (
    <>
      <SceneHeader
        name={name}
        icon={<MessageSquareCode size={18} aria-hidden />}
        back={
          <BackLink to="/project/$teamId/ai/prompts" memoryKey="ai-prompts">
            Prompts
          </BackLink>
        }
        actions={
          data &&
          shown &&
          !editing && (
            <>
              <StarButton type="prompt" ref={name} name={name} href={`/project/${team.id}/ai/prompts/${encodeURIComponent(name)}`} />
              <Menu align="end" trigger={<IconButton label="More" icon={<Ellipsis size={16} aria-hidden />} />}>
                <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={() => setCopying(true)}>
                  Duplicate
                </MenuItem>
                <MenuItem icon={<Archive size={14} aria-hidden />} danger onSelect={() => setArchiving(true)}>
                  Archive
                </MenuItem>
              </Menu>
              <Button variant="primary" size="sm" icon={<Plus size={14} aria-hidden />} onClick={() => setEditing(shown)}>
                {shown.is_latest ? 'New version' : `New version from v${shown.version}`}
              </Button>
            </>
          )
        }
      />
      {detail.error && <ErrorState error={detail.error} onRetry={() => void detail.refetch()} />}
      {detail.isPending && <LoadingState />}
      {data && shown && latest && editing && (
        <Editor
          key={editing.id}
          teamId={team.id}
          start={editing}
          latest={latest}
          onDone={(published) => {
            setEditing(null)
            if (published) change({ version: undefined, compare: undefined, tab: undefined })
          }}
        />
      )}
      {data && shown && !editing && (
        <div className="grid items-start gap-4 lg:grid-cols-[minmax(0,1fr)_20rem]">
          <div className="min-w-0">
            <h2 className="text-base font-semibold">Version {shown.version}</h2>
            <p className="mb-3 flex flex-wrap gap-x-2 text-muted">
              <span>{shown.is_latest ? 'The newest version' : `The newest is version ${shown.latest_version}`}</span>·<span>{authorName(shown.created_by)}</span>·
              <TimeAgo value={shown.created_at} />
              {shown.labels.map((label) => (
                <Badge key={label}>{label}</Badge>
              ))}
            </p>
            {shown.version_description && <p className="mb-3 wrap-anywhere">{shown.version_description}</p>}
            <Tabs
              label="About the prompt"
              value={tab}
              onChange={(next) => change({ tab: next === 'overview' ? undefined : next })}
              tabs={[
                { value: 'overview', label: 'Overview', content: <Overview versions={data.versions} shown={shown} compare={compare} onCompare={(other) => change({ compare: other })} /> },
                { value: 'code', label: 'Code', content: <HowToFetch name={name} token={team.api_token} shown={shown} label={(data.labels.find((one) => one.name === 'production') ?? data.labels[0])?.name} /> },
                { value: 'usage', label: 'Usage', content: <Usage teamId={team.id} name={name} /> },
                {
                  value: 'history',
                  label: 'History',
                  content: (
                    <History
                      teamId={team.id}
                      versions={data.versions}
                      onUse={setEditing}
                      onCompare={(other) => change({ tab: undefined, version: undefined, compare: other })}
                    />
                  ),
                },
              ]}
            />
          </div>
          <div className="flex flex-col gap-4">
            <Labels teamId={team.id} name={name} detail={data} version={shown.version} />
            {data.referenced_by.length > 0 && <ContainedIn parents={data.referenced_by} />}
            <Versions versions={data.versions} shown={shown.version} />
          </div>
        </div>
      )}
      <DuplicatePrompt teamId={team.id} name={copying ? name : null} onClose={() => setCopying(false)} />
      <ConfirmDialog
        open={archiving}
        onOpenChange={setArchiving}
        title={`Archive ${name}?`}
        confirmLabel="Archive prompt"
        onConfirm={() => archive.mutate()}
        pending={archive.isPending}
        error={archive.error}
      >
        Apps that fetch this prompt get an error from then on. The list of prompts can show archived ones and restore them.
      </ConfirmDialog>
    </>
  )
}

interface OverviewProps {
  versions: Prompt[]
  shown: Prompt
  compare: number | undefined
  onCompare: (version: number | undefined) => void
}

function Overview({ versions, shown, compare, onCompare }: OverviewProps) {
  const others = versions.filter(({ version }) => version !== shown.version)
  const other = others.find(({ version }) => version === compare)
  // The older one is always on the side of what was taken out.
  const [before, after] = other && other.version > shown.version ? [shown, other] : [other, shown]
  return (
    <div className="flex flex-col gap-3">
      {others.length > 0 && (
        <div className="flex flex-wrap items-center gap-2">
          {other ? (
            <>
              <span className="text-muted">Version {shown.version} compared with</span>
              <Select
                inline
                aria-label="Compare with"
                value={String(other.version)}
                options={others.map(({ version }) => ({ value: String(version), label: `Version ${version}` }))}
                onChange={(value) => onCompare(Number(value))}
              />
              <Button size="sm" icon={<X size={14} aria-hidden />} onClick={() => onCompare(undefined)}>
                Stop comparing
              </Button>
            </>
          ) : (
            <Button size="sm" icon={<GitCompare size={14} aria-hidden />} onClick={() => onCompare((others.find(({ version }) => version < shown.version) ?? others[0])?.version)}>
              Compare versions
            </Button>
          )}
        </div>
      )}
      {before && after && other ? (
        <>
          <Diff label={`Changes from version ${before.version} to ${after.version}`} before={asText(before.prompt)} after={asText(after.prompt)} />
          {configText(before) !== configText(after) && (
            <section aria-label="Changes of the configuration">
              <h3 className="mb-1.5 font-semibold">Configuration</h3>
              <Diff label="Changes of the configuration" before={configText(before)} after={configText(after)} />
            </section>
          )}
        </>
      ) : (
        <>
          <CodeBlock code={asText(shown.prompt)} label="Prompt" />
          {shown.config && (
            <section aria-label="Configuration">
              <h3 className="mb-1.5 font-semibold">Configuration</h3>
              <CodeBlock code={configText(shown)} label="Configuration" />
            </section>
          )}
        </>
      )}
    </div>
  )
}

function Editor({ teamId, start, latest: newest, onDone }: { teamId: number; start: Prompt; latest: Prompt; onDone: (published: boolean) => void }) {
  const queryClient = useQueryClient()
  // That of the moment when somebody began. If a colleague publishes meanwhile, the server refuses, and nobody is overwritten.
  const [latest] = useState(newest)
  const isText = typeof start.prompt === 'string'
  const live = { prompt: asText(latest.prompt), config: configText(latest) }
  const [prompt, setPrompt] = useState(asText(start.prompt))
  const [config, setConfig] = useState(configText(start))
  const [isReviewing, setReviewing] = useState(false)
  const isTouched = prompt !== asText(start.prompt) || config !== configText(start)
  const isDirty = prompt !== live.prompt || config !== live.config
  const publish = useMutation({
    mutationFn: ({ note }: { note: string }) => {
      const read = (text: string, what: string): unknown => {
        try {
          return JSON.parse(text)
        } catch {
          throw new Error(`${what} is not valid JSON.`)
        }
      }
      return publishPrompt(teamId, latest.name, {
        base_version: latest.version,
        prompt: isText ? prompt : read(prompt, 'The prompt'),
        ...(config !== live.config && { config: config.trim() === '' ? null : read(config, 'The configuration') }),
        ...(note.trim() !== '' && { version_description: note }),
      })
    },
    onSuccess: async ({ version }) => {
      await queryClient.invalidateQueries({ queryKey: ['ai-prompts', teamId] })
      toast.success(`Version ${version} published`)
      onDone(true)
    },
  })
  const next = latest.version + 1
  return (
    <Panel
      title={`New version ${next}`}
      description={start.is_latest ? 'Your app gets it as soon as it is published, unless it asks for a label or a version.' : `Starts with the text of version ${start.version}.`}
    >
      <UnsavedGuard when={isTouched && !publish.isPending && !publish.isSuccess} />
      <Form<object> onSubmit={() => setReviewing(true)}>
        <Field label={isText ? 'Prompt' : 'Prompt (list of messages as JSON)'} name="prompt" hint={isText && 'Your app can fill in {{names}}. @@@prompt:name=tone|label=production@@@ puts in the prompt “tone”.'}>
          <TextArea required mono rows={18} value={prompt} onChange={(event) => setPrompt(event.target.value)} />
        </Field>
        <Field label="Configuration" name="config" hint='Optional JSON for your app, such as {"model": "…", "temperature": 0}. No secrets.'>
          <TextArea mono rows={3} value={config} onChange={(event) => setConfig(event.target.value)} />
        </Field>
        <div className="flex gap-2">
          <Button type="submit" variant="primary" disabledReason={isDirty ? undefined : 'Nothing has changed yet.'}>
            Publish version {next}
          </Button>
          <Button onClick={() => onDone(false)}>Cancel</Button>
        </div>
      </Form>
      <Dialog
        open={isReviewing}
        onOpenChange={(open) => {
          setReviewing(open)
          if (!open) publish.reset()
        }}
        title="Review changes"
        description={`From version ${latest.version} to version ${next}`}
        size="lg"
      >
        <Form<{ note: string }> onSubmit={publish.mutate} error={publish.error}>
          {prompt !== live.prompt && <Diff label="Changes of the prompt" before={live.prompt} after={prompt} />}
          {config !== live.config && <Diff label="Changes of the configuration" before={live.config} after={config} />}
          <TextField label="What changed?" name="note" maxLength={400} placeholder="Optional, for the history" autoComplete="off" />
          <DialogActions>
            <Button onClick={() => setReviewing(false)}>Back</Button>
            <Button type="submit" variant="primary" loading={publish.isPending}>
              Publish
            </Button>
          </DialogActions>
        </Form>
      </Dialog>
    </Panel>
  )
}

function Labels({ teamId, name, detail, version }: { teamId: number; name: string; detail: PromptDetail; version: number }) {
  const queryClient = useQueryClient()
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['ai-prompts', teamId] })
  const set = useMutation({
    mutationFn: (label: string) => setPromptLabel(teamId, name, label, version),
    onSuccess: refresh,
  })
  const remove = useMutation({
    mutationFn: ({ label }: { label: string; from: number }) => removePromptLabel(teamId, name, label),
    onSuccess: async (_, { label, from }) => {
      toast.undo(`Label ${label} removed`, () => setPromptLabel(teamId, name, label, from).finally(refresh))
      await refresh()
    },
    onError: (error) => toast.error(error.message),
  })
  return (
    <Panel title="Labels" description="Your app can ask for a label and gets the version that has it.">
      {detail.labels.length > 0 && (
        <ul aria-label="Labels" className="mb-3 flex flex-col gap-1">
          {detail.labels.map((label) => (
            <li key={label.name} className="flex items-center gap-2">
              <span className="min-w-0 flex-1 wrap-anywhere">
                <Badge {...(label.version === version && { tone: 'success' as const })}>{label.name}</Badge> on version {label.version}
              </span>
              <IconButton size="sm" label={`Remove ${label.name}`} icon={<X size={14} aria-hidden />} onClick={() => remove.mutate({ label: label.name, from: label.version })} />
            </li>
          ))}
        </ul>
      )}
      <Form<{ label: string }> onSubmit={({ label }) => set.mutate(label.trim())} error={set.error}>
        <TextField label={`Put a label on version ${version}`} name="label" placeholder="production" required autoComplete="off" />
        <div>
          <Button type="submit" loading={set.isPending}>
            Set label
          </Button>
        </div>
      </Form>
    </Panel>
  )
}

function ContainedIn({ parents }: { parents: PromptDetail['referenced_by'] }) {
  return (
    <Panel title="Contained in" description="These prompts change with this one, unless they name a version.">
      <ul aria-label="Contained in" className="flex flex-col gap-1">
        {parents.map(({ name, label, version }) => (
          <li key={`${name} ${label ?? version}`} className="wrap-anywhere">
            <Link from="/project/$teamId/ai/prompts/$name" to="." params={(old) => ({ ...old, name })} search={{}} className="font-medium hover:underline">
              {name}
            </Link>{' '}
            <span className="text-muted">{label === null ? `version ${version}` : `label ${label}`}</span>
          </li>
        ))}
      </ul>
    </Panel>
  )
}

function Versions({ versions, shown }: { versions: Prompt[]; shown: number }) {
  return (
    <Panel title="Versions" flush>
      <ol aria-label="Versions" className="max-h-96 overflow-y-auto p-1">
        {versions.map((one) => (
          <li key={one.id}>
            <Link
              from="/project/$teamId/ai/prompts/$name"
              to="."
              search={(before) => ({ ...before, version: one.is_latest ? undefined : one.version, compare: undefined })}
              replace
              aria-current={one.version === shown ? 'true' : undefined}
              className={cx('block rounded-sm px-3 py-1.5 hover:bg-sunken', one.version === shown && 'bg-accent-soft')}
            >
              <span className="font-medium">Version {one.version}</span>{' '}
              <span className="text-xs text-muted">
                <TimeAgo value={one.created_at} /> {one.created_by && `by ${authorName(one.created_by)}`}
              </span>
              {one.version_description && <span className="block text-muted wrap-anywhere">{one.version_description}</span>}
            </Link>
          </li>
        ))}
      </ol>
    </Panel>
  )
}

/** Who has changed what, with the way back to an old version. */
function History({ teamId, versions, onUse, onCompare }: { teamId: number; versions: Prompt[]; onUse: (version: Prompt) => void; onCompare: (version: number) => void }) {
  const columns: Column<Prompt>[] = [
    { id: 'version', header: 'Version', cell: (row) => `Version ${row.version}`, sortValue: (row) => row.version },
    { id: 'what', header: 'What changed', belowOnPhone: true, cell: (row) => <span className="wrap-anywhere">{row.version_description || '–'}</span> },
    {
      id: 'labels',
      header: 'Labels',
      belowOnPhone: true,
      cell: (row) => (
        <span className="flex flex-wrap gap-1">
          {row.labels.map((label) => (
            <Badge key={label}>{label}</Badge>
          ))}
        </span>
      ),
    },
    { id: 'by', header: 'Author', belowOnPhone: true, cell: (row) => authorName(row.created_by) },
    { id: 'at', header: 'Published', belowOnPhone: true, cell: (row) => <TimeAgo value={row.created_at} />, sortValue: (row) => row.created_at },
  ]
  return (
    <div className="rounded-lg border border-line bg-surface">
      <DataTable
        label="History"
        columns={columns}
        rows={versions}
        rowKey={(row) => row.id}
        rowLink={(row) =>
          linkOptions({ to: '/project/$teamId/ai/prompts/$name', params: { teamId, name: row.name }, search: { version: row.is_latest ? undefined : row.version } })
        }
        rowMenu={(row) =>
          row.is_latest
            ? [{ label: 'Edit as a new version', icon: <Plus size={14} aria-hidden />, onSelect: () => onUse(row) }]
            : [
                { label: 'Restore as a new version', icon: <Plus size={14} aria-hidden />, onSelect: () => onUse(row) },
                { label: 'Compare with the newest', icon: <GitCompare size={14} aria-hidden />, onSelect: () => onCompare(row.version) },
              ]
        }
      />
    </div>
  )
}

function HowToFetch({ name, token, shown, label }: { name: string; token: string; shown: Prompt; label: string | undefined }) {
  const { origin } = window.location
  const curl = `curl '${origin}/api/environments/@current/llm_prompts/name/${name}/?token=${token}' \\
  -H 'Authorization: Bearer <personal API key with llm_prompt:read>'`
  const python = `from posthog import Posthog
from posthog.ai.prompts import Prompts

client = Posthog("${token}", host="${origin}", secret_key="<personal API key with llm_prompt:read>")
prompts = Prompts(client)

found = prompts.get("${name}", ${label === undefined ? '' : `label="${label}", `}with_metadata=True, fallback="What to say if the server is away")
text = prompts.compile(found.prompt, {"name": "value"})
# Send found.name and found.version as $ai_prompt_name and $ai_prompt_version with your calls.`
  const node = `import { Prompts } from '@posthog/ai'
import { PostHog } from 'posthog-node'

const client = new PostHog('${token}', { host: '${origin}', personalApiKey: '<personal API key with llm_prompt:read>' })
const prompts = new Prompts({ posthog: client })

const found = await prompts.get('${name}', { ${label === undefined ? '' : `label: '${label}', `}fallback: 'What to say if the server is away' })
const text = prompts.compile(found.prompt, { name: 'value' })
// Send found.name and found.version as $ai_prompt_name and $ai_prompt_version with your calls.`
  const [language, setLanguage] = useState<'curl' | 'python' | 'node'>('python')
  return (
    <div className="flex flex-col gap-3">
      <p className="text-muted">The SDKs keep the prompt for some minutes, and use the fallback when the server cannot be reached.</p>
      <Tabs
        label="Language"
        value={language}
        onChange={setLanguage}
        tabs={[
          { value: 'python', label: 'Python', content: <CodeBlock code={python} label="Example" /> },
          { value: 'node', label: 'Node.js', content: <CodeBlock code={node} label="Example" /> },
          { value: 'curl', label: 'curl', content: <CodeBlock code={curl} label="Example" /> },
        ]}
      />
      <p className="text-muted">
        With curl, <code className="font-mono text-xs">&amp;label=production</code> or <code className="font-mono text-xs">&amp;version={shown.version}</code> at the end of the address asks for another version.
      </p>
      <Banner>The key is secret. Fetch prompts on your server, never in a web page or an app.</Banner>
    </div>
  )
}

/** How often the versions were used, from the properties that the SDKs send with each call. */
function Usage({ teamId, name }: { teamId: number; name: string }) {
  const { team } = useCurrentProject()
  const filter = { type: 'event' as const, key: '$ai_prompt_name', operator: 'exact' as const, value: [name] }
  const place = { filters: { date_from: '-30d', date_to: null }, search: { filters: [filter] }, withoutTests: false }
  const query = trend(place, [{ event: '$ai_generation', name: 'Calls' }], { breakdown: '$ai_prompt_version' })
  const run = useQueryRun<TrendResult[]>(teamId, { query })
  const traces = useAiList(teamId, 'traces', { ...place.filters, properties: JSON.stringify([filter]) })
  const columns: Column<Trace>[] = [
    { id: 'name', header: 'Trace', cell: (row) => <span className="wrap-anywhere">{row.name || row.id}</span> },
    { id: 'person', header: 'Person', belowOnPhone: true, cell: (row) => <PersonName person={{ distinctId: row.distinct_id }} /> },
    { id: 'latency', header: 'Latency', align: 'right', belowOnPhone: true, cell: (row) => formatSeconds(row.latency) },
    { id: 'cost', header: 'Cost', align: 'right', cell: (row) => formatCost(row.cost) },
    { id: 'time', header: 'Time', belowOnPhone: true, cell: (row) => <TimeAgo value={row.started_at} /> },
  ]
  const none = (
    <EmptyState title="Not used in the last 30 days">
      Calls count when they have the properties <code className="font-mono text-xs">$ai_prompt_name</code> and <code className="font-mono text-xs">$ai_prompt_version</code>. The tab “Code” shows where your app gets both.
    </EmptyState>
  )
  return (
    <div className="flex flex-col gap-4">
      <Panel
        title="Calls by version, last 30 days"
        actions={
          <AppLink href={newInsightLink(teamId, query, { name: `Calls with ${name}` })} className="font-medium text-accent hover:underline">
            Open as new insight
          </AppLink>
        }
      >
        <QueryView run={run} minHeight="14rem">
          {({ results }) =>
            results.every(({ count }) => !count) ? none : <TimeSeriesChart title="Calls by version" results={results} interval="day" timezone={team.timezone} height={220} display="bar" stacked />
          }
        </QueryView>
      </Panel>
      <Panel title="Traces" flush>
        <DataTable
          label="Traces"
          columns={columns}
          rows={traces.rows}
          rowKey={(row) => row.id}
          error={traces.error}
          onRetry={traces.refetch}
          more={traces.more}
          rowLink={(row) => linkOptions({ to: '/project/$teamId/ai/traces/$traceId', params: { teamId, traceId: row.id } })}
          empty={none}
        />
      </Panel>
    </div>
  )
}
