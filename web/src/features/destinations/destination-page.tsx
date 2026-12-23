import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useParams, useSearch } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { ConfirmDialog } from '@/components/dialog'
import { Field, Input, TextArea } from '@/components/field'
import { Form } from '@/components/form'
import { MovedNote } from '@/components/moved-note'
import { PageHeader, Panel } from '@/components/page'
import { ErrorState, LoadingState } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'

import {
  createDestination,
  deleteDestination,
  type Destination,
  destinationKeys,
  destinationQuery,
  type Template,
  templatesQuery,
  testDestination,
  type TestResult,
  updateDestination,
} from './api'
import { Deliveries } from './deliveries'
import { StateBadge } from './destinations-page'
import { completeFilters, FiltersEditor, isOnlyIssues } from './filters'
import { findMistakes, InputFields, swapDefaults, toInputs, toTexts } from './inputs'

function BackLink() {
  const teamId = useTeamId()
  return (
    <Link
      to="/project/$teamId/destinations"
      params={{ teamId }}
      search={{ tab: undefined }}
      className="hover:text-text"
    >
      Destinations
    </Link>
  )
}

/** First asks what it shall be. */
export function NewDestinationPage() {
  const teamId = useTeamId()
  const { template: chosen } = useSearch({ from: '/signed-in/project/$teamId/destinations/new' })
  const templates = useQuery(templatesQuery(teamId))
  const template = templates.data?.find(({ id }) => id === chosen)
  if (template) {
    return (
      <>
        <PageHeader title={`New destination: ${template.name}`} description={template.description} back={<BackLink />} />
        <Editor key={template.id} template={template} saved={null} />
      </>
    )
  }
  return (
    <>
      <PageHeader title="New destination" description="Where shall the events go?" back={<BackLink />} />
      {templates.error ? (
        <ErrorState error={templates.error} onRetry={() => void templates.refetch()} />
      ) : !templates.data ? (
        <LoadingState />
      ) : (
        <ul className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
          {templates.data.map(({ id, name, description }) => (
            <li key={id}>
              <Link
                to="/project/$teamId/destinations/new"
                params={{ teamId }}
                search={{ template: id }}
                className="flex h-full flex-col gap-1 rounded-lg border border-line bg-surface p-4 hover:border-accent"
              >
                <span className="font-semibold">{name}</span>
                <span className="text-muted">{description}</span>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </>
  )
}

export function DestinationPage() {
  const teamId = useTeamId()
  const { destinationId } = useParams({ from: '/signed-in/project/$teamId/destinations/$destinationId' })
  const { tab = 'settings' } = useSearch({ from: '/signed-in/project/$teamId/destinations/$destinationId' })
  const navigate = useNavigate()
  const client = useQueryClient()
  const templates = useQuery(templatesQuery(teamId))
  const destination = useQuery(destinationQuery(teamId, destinationId))
  const [isDeleting, setDeleting] = useState(false)
  const refresh = () => client.invalidateQueries({ queryKey: destinationKeys(teamId) })
  const toggle = useMutation({
    mutationFn: (enabled: boolean) => updateDestination(teamId, destinationId, { enabled }),
    onSuccess: async (_, enabled) => {
      await refresh()
      toast.success(enabled ? 'Destination switched on' : 'Destination switched off')
    },
    onError: (error) => toast.error('This did not work', error.message),
  })
  const remove = useMutation({
    mutationFn: () => deleteDestination(teamId, destinationId),
    onSuccess: async () => {
      client.removeQueries({ queryKey: destinationQuery(teamId, destinationId).queryKey })
      await navigate({
        to: '/project/$teamId/destinations',
        params: { teamId },
        search: { tab: undefined },
      })
      await refresh()
      toast.success('Destination deleted')
    },
  })
  const failed = destination.error ?? templates.error
  if (failed) {
    return (
      <ErrorState
        isPage
        error={failed}
        onRetry={() => {
          void destination.refetch()
          void templates.refetch()
        }}
      />
    )
  }
  if (!destination.data || !templates.data) return <LoadingState />
  const saved = destination.data
  const template = templates.data.find(({ id }) => id === saved.template_id)
  return (
    <>
      <PageHeader
        title={saved.name}
        description={template?.name}
        back={<BackLink />}
        actions={
          <>
            <StateBadge {...saved} />
            <Button loading={toggle.isPending} onClick={() => toggle.mutate(!saved.enabled)}>
              {saved.enabled ? 'Switch off' : 'Switch on'}
            </Button>
            <Button variant="danger" onClick={() => setDeleting(true)}>
              Delete
            </Button>
          </>
        }
      />
      <div className="flex flex-col gap-4">
        {saved.moved_note !== null && (
          <MovedNote note={saved.moved_note} start={() => toggle.mutate(true)} pending={toggle.isPending} />
        )}
        {saved.disabled_reason !== null && (
          <Banner tone="danger">
            This destination was switched off. {saved.disabled_reason} Events since then are not sent. What was waiting
            is sent if you switch it on again within 7 days.
          </Banner>
        )}
        <Tabs
          label="Parts of this destination"
          value={tab}
          onChange={(next) =>
            void navigate({
              to: '/project/$teamId/destinations/$destinationId',
              params: { teamId, destinationId },
              search: { tab: next === 'settings' ? undefined : next, status: undefined },
            })
          }
          tabs={[
            {
              value: 'settings',
              label: 'Settings',
              content: template ? (
                <Editor key={saved.id} template={template} saved={saved} />
              ) : (
                <Banner tone="danger">This kind of destination does not exist any more.</Banner>
              ),
            },
            { value: 'deliveries', label: 'Deliveries', content: <Deliveries destination={saved} /> },
          ]}
        />
      </div>
      <ConfirmDialog
        open={isDeleting}
        onOpenChange={setDeleting}
        title="Delete this destination?"
        confirmLabel="Delete destination"
        onConfirm={() => remove.mutate()}
        pending={remove.isPending}
        error={remove.error}
      >
        No more events are sent to it, and its list of deliveries is lost. This cannot be undone.
      </ConfirmDialog>
    </>
  )
}

const draftOf = (template: Template, saved: Destination | null) => ({
  name: saved?.name ?? template.name,
  description: saved?.description ?? '',
  texts: toTexts(template.inputs, saved?.inputs ?? null),
  filters: saved?.filters ?? {},
})
type Draft = ReturnType<typeof draftOf>

function Editor({ template, saved }: { template: Template; saved: Destination | null }) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const client = useQueryClient()
  const [draft, setDraft] = useState(() => draftOf(template, saved))
  const [start, setStart] = useState(draft)
  const [showMistakes, setShowMistakes] = useState(false)
  const edit = (next: Partial<Draft>) => setDraft((before) => ({ ...before, ...next }))
  const editFilters = (filters: Draft['filters']) => {
    const toIssues = isOnlyIssues(filters)
    const isSwap = toIssues !== isOnlyIssues(draft.filters)
    edit({ filters, ...(isSwap && { texts: swapDefaults(template.inputs, draft.texts, toIssues) }) })
  }
  const isDirty = JSON.stringify(draft) !== JSON.stringify(start)
  const mistakes = findMistakes(template.inputs, draft.texts)
  const hasMistakes = Object.keys(mistakes).length > 0

  const body = () => ({
    name: draft.name,
    description: draft.description,
    inputs: toInputs(template.inputs, draft.texts, saved?.inputs ?? null),
    filters: completeFilters(draft.filters),
  })
  const save = useMutation({
    mutationFn: (sent: ReturnType<typeof body>) =>
      saved
        ? updateDestination(teamId, saved.id, sent)
        : createDestination(teamId, { ...sent, template_id: template.id }),
    onSuccess: async (stored) => {
      const next = draftOf(template, stored)
      setDraft(next)
      setStart(next)
      client.setQueryData(destinationQuery(teamId, stored.id).queryKey, stored)
      await client.invalidateQueries({ queryKey: destinationKeys(teamId) })
      toast.success(saved ? 'Changes saved' : 'Destination created')
      if (!saved) {
        await navigate({
          to: '/project/$teamId/destinations/$destinationId',
          params: { teamId, destinationId: stored.id },
          search: { tab: undefined, status: undefined },
          ignoreBlocker: true,
        })
      }
    },
  })
  const test = useMutation({
    mutationFn: ({ inputs, filters }: ReturnType<typeof body>) =>
      testDestination(teamId, { template_id: template.id, inputs, filters, ...(saved && { id: saved.id }) }),
  })
  const checked = (then: () => void) => {
    setShowMistakes(hasMistakes)
    if (!hasMistakes) then()
  }
  return (
    <>
      <UnsavedGuard when={isDirty && !save.isPending} />
      <Form onSubmit={() => checked(() => save.mutate(body()))} error={save.error ?? test.error}>
        <Panel title="Destination">
          <div className="flex max-w-2xl flex-col gap-4">
            <Field label="Name" name="name">
              <Input value={draft.name} onValueChange={(name) => edit({ name })} required maxLength={400} />
            </Field>
            <Field label="Description (optional)" name="description">
              <TextArea rows={2} value={draft.description} onChange={(event) => edit({ description: event.target.value })} />
            </Field>
            <InputFields
              fields={template.inputs}
              texts={draft.texts}
              saved={saved?.inputs ?? null}
              mistakes={showMistakes ? mistakes : {}}
              onChange={(key, text) => edit({ texts: { ...draft.texts, [key]: text } })}
            />
            <TemplateHelp />
          </div>
        </Panel>
        <Panel title="Which events" description="An event is sent once, with its person as it was then.">
          <FiltersEditor teamId={teamId} filters={draft.filters} onChange={editFilters} />
        </Panel>
        {test.data && <TestAnswer result={test.data} />}
        <div className="flex flex-wrap gap-2">
          <Button type="submit" variant="primary" loading={save.isPending} disabled={saved !== null && !isDirty}>
            {saved ? 'Save' : 'Create destination'}
          </Button>
          <Button loading={test.isPending} onClick={() => checked(() => test.mutate(body()))}>
            Send a test
          </Button>
        </div>
      </Form>
    </>
  )
}

function TestAnswer({ result }: { result: TestResult }) {
  const what = result.is_example ? `a made-up "${result.event}" event` : `the last "${result.event}" event`
  return (
    <Banner tone={result.ok ? 'success' : 'danger'}>
      <div className="flex flex-col gap-2">
        <p>{result.ok ? `It worked with ${what}.` : `It did not work with ${what}. ${result.error ?? ''}`}</p>
        {result.answer !== '' && <CodeBlock code={result.answer} />}
      </div>
    </Banner>
  )
}

const EXAMPLES = [
  ['{event.event}', 'name of the event'],
  ['{event.properties.$current_url}', 'a property of the event'],
  ["{person.properties.plan ?? 'free'}", 'a property of the person, or something else if it is missing'],
  ['{person.name}', 'e-mail address or name of the person'],
  ["{formatDateTime(event.timestamp, '%Y-%m-%d %H:%i')}", 'the time'],
  ['\\{', 'a curly bracket'],
] as const

function TemplateHelp() {
  return (
    <details className="text-muted">
      <summary className="cursor-pointer">Values you can use in these fields</summary>
      <dl className="mt-2 grid gap-x-4 gap-y-1 sm:grid-cols-[auto_1fr]">
        {EXAMPLES.map(([code, meaning]) => (
          <div key={code} className="contents">
            <dt className="font-mono text-xs wrap-anywhere text-text">{code}</dt>
            <dd>{meaning}</dd>
          </div>
        ))}
      </dl>
    </details>
  )
}
