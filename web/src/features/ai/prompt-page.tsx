import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { Archive, X } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { ConfirmDialog } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { ErrorState, LoadingState } from '@/components/states'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { cx } from '@/lib/cx'

import { archivePrompt, type Prompt, type PromptDetail, promptQuery, publishPrompt, removePromptLabel, setPromptLabel } from './api'

const route = getRouteApi('/signed-in/project/$teamId/ai/prompts/$name')

const asText = (prompt: unknown) => (typeof prompt === 'string' ? prompt : JSON.stringify(prompt, null, 2))

export function PromptPage() {
  const { team } = useCurrentProject()
  const { name } = route.useParams()
  const { version } = route.useSearch()
  const navigate = route.useNavigate()
  const queryClient = useQueryClient()
  const detail = useQuery(promptQuery(team.id, name))
  const [archiving, setArchiving] = useState(false)
  const archive = useMutation({
    mutationFn: () => archivePrompt(team.id, name),
    onSuccess: async () => {
      await navigate({ to: '/project/$teamId/ai/prompts', params: { teamId: team.id }, search: {} })
      await queryClient.invalidateQueries({ queryKey: ['ai-prompts', team.id] })
      toast.success('Prompt archived')
    },
  })
  const { data } = detail
  const shown = data?.versions.find((one) => one.version === version) ?? data?.prompt
  return (
    <>
      <PageHeader
        title={name}
        back={
          <Link to="/project/$teamId/ai/prompts" params={{ teamId: team.id }} className="hover:underline">
            Prompts
          </Link>
        }
        actions={
          data && (
            <Button icon={<Archive size={14} aria-hidden />} onClick={() => setArchiving(true)}>
              Archive
            </Button>
          )
        }
      />
      {detail.error && <ErrorState error={detail.error} onRetry={() => void detail.refetch()} />}
      {detail.isPending && <LoadingState />}
      {data && shown && (
        <div className="grid items-start gap-4 lg:grid-cols-[minmax(0,1fr)_20rem]">
          <div className="flex min-w-0 flex-col gap-4">
            {shown.is_latest ? (
              <Editor key={shown.id} teamId={team.id} saved={shown} />
            ) : (
              <Panel title={`Version ${shown.version}`} description={shown.version_description ?? undefined}>
                <CodeBlock code={asText(shown.prompt)} label="Prompt" />
              </Panel>
            )}
            <HowToFetch name={name} token={team.api_token} />
          </div>
          <div className="flex flex-col gap-4">
            <Labels teamId={team.id} name={name} detail={data} version={shown.version} />
            {data.referenced_by.length > 0 && <ContainedIn parents={data.referenced_by} />}
            <History versions={data.versions} shown={shown.version} />
          </div>
        </div>
      )}
      <ConfirmDialog
        open={archiving}
        onOpenChange={setArchiving}
        title={`Archive ${name}?`}
        confirmLabel="Archive prompt"
        onConfirm={() => archive.mutate()}
        pending={archive.isPending}
        error={archive.error}
      >
        Apps that fetch this prompt get an error from then on. All versions and labels go with it.
      </ConfirmDialog>
    </>
  )
}

function Editor({ teamId, saved }: { teamId: number; saved: Prompt }) {
  const queryClient = useQueryClient()
  const isText = typeof saved.prompt === 'string'
  const before = { prompt: asText(saved.prompt), config: saved.config ? JSON.stringify(saved.config, null, 2) : '' }
  const [prompt, setPrompt] = useState(before.prompt)
  const [config, setConfig] = useState(before.config)
  const isDirty = prompt !== before.prompt || config !== before.config
  const publish = useMutation({
    mutationFn: ({ note }: { note: string }) => {
      const read = (text: string, what: string): unknown => {
        try {
          return JSON.parse(text)
        } catch {
          throw new Error(`${what} is not valid JSON.`)
        }
      }
      return publishPrompt(teamId, saved.name, {
        base_version: saved.version,
        prompt: isText ? prompt : read(prompt, 'The prompt'),
        ...(config !== before.config && { config: config.trim() === '' ? null : read(config, 'The configuration') }),
        ...(note.trim() !== '' && { version_description: note }),
      })
    },
    onSuccess: async ({ version }) => {
      await queryClient.invalidateQueries({ queryKey: ['ai-prompts', teamId] })
      toast.success(`Version ${version} published`)
    },
  })
  return (
    <Panel title={`Version ${saved.version}`} description={saved.version_description ?? 'The newest version'}>
      <UnsavedGuard when={isDirty && !publish.isPending} />
      <Form<{ note: string }> onSubmit={publish.mutate} error={publish.error}>
        <Field label={isText ? 'Prompt' : 'Prompt (list of messages as JSON)'} name="prompt" hint={isText && 'Your app can fill in {{names}}. @@@prompt:name=tone|label=production@@@ puts in the prompt “tone”.'}>
          <TextArea required mono rows={14} value={prompt} onChange={(event) => setPrompt(event.target.value)} />
        </Field>
        <Field label="Configuration" name="config" hint='Optional JSON for your app, such as {"model": "…", "temperature": 0}. No secrets.'>
          <TextArea mono rows={3} value={config} onChange={(event) => setConfig(event.target.value)} />
        </Field>
        <TextField label="What has changed" name="note" maxLength={400} autoComplete="off" />
        <div>
          <Button type="submit" variant="primary" disabled={!isDirty} loading={publish.isPending}>
            Publish version {saved.version + 1}
          </Button>
        </div>
      </Form>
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
    mutationFn: (label: string) => removePromptLabel(teamId, name, label),
    onSuccess: refresh,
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
              <IconButton size="sm" label={`Remove ${label.name}`} icon={<X size={14} aria-hidden />} onClick={() => remove.mutate(label.name)} />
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

function History({ versions, shown }: { versions: Prompt[]; shown: number }) {
  return (
    <Panel title="Versions" flush>
      <ol aria-label="Versions" className="max-h-96 overflow-y-auto p-1">
        {versions.map((one) => (
          <li key={one.id}>
            <Link
              from="/project/$teamId/ai/prompts/$name"
              to="."
              search={{ version: one.is_latest ? undefined : one.version }}
              aria-current={one.version === shown ? 'true' : undefined}
              className={cx('block rounded-sm px-3 py-1.5 hover:bg-sunken', one.version === shown && 'bg-accent-soft')}
            >
              <span className="font-medium">Version {one.version}</span>{' '}
              <span className="text-xs text-muted">
                <TimeAgo value={one.created_at} /> {one.created_by && `by ${one.created_by.first_name || one.created_by.email}`}
              </span>
              {one.version_description && <span className="block text-muted wrap-anywhere">{one.version_description}</span>}
            </Link>
          </li>
        ))}
      </ol>
    </Panel>
  )
}

function HowToFetch({ name, token }: { name: string; token: string }) {
  const code = `curl '${window.location.origin}/api/environments/@current/llm_prompts/name/${name}/?token=${token}' \\
  -H 'Authorization: Bearer <personal API key with llm_prompt:read>'`
  return (
    <Panel title="Fetch it" description="PostHog's SDKs do this for you, with a cache. Add &label=production or &version=1 for another version.">
      <CodeBlock code={code} label="Example" />
      <div className="mt-3">
        <Banner>The key is secret. Fetch prompts on your server, never in a web page or an app.</Banner>
      </div>
    </Panel>
  )
}
