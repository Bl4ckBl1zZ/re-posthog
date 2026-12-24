import { useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { Form } from '@/components/form'
import { Panel } from '@/components/page'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'

import { createDestination, type Destination, destinationKeys, destinationQuery, type DestinationFilters, type Template, updateDestination } from './api'
import { completeFilters, FiltersEditor, isOnlyIssues } from './filters'
import { findMistakes, InputFields, swapDefaults, toInputs, toTexts } from './inputs'
import { draftsOf, findMappingMistakes, MappingsEditor, toMappings } from './mappings'
import { TestPanel } from './test-panel'
import { TriggerOptions } from './trigger-options'
import { Volume } from './volume'

const draftOf = (template: Template, saved: Destination | null, filters: DestinationFilters = {}) => {
  const texts = toTexts(template.inputs, saved?.inputs ?? null)
  return {
    // A new one about errors starts with the texts for them.
    texts: !saved && isOnlyIssues(filters) ? swapDefaults(template.inputs, texts, true) : texts,
    filters: saved?.filters ?? filters,
    masking: saved?.masking ?? null,
    mappings: draftsOf(template.inputs, saved?.mappings ?? []),
  }
}
type Draft = ReturnType<typeof draftOf>

interface EditorProps {
  template: Template
  saved: Destination | null
  /** Of a new one. That of a saved one is changed in the head of the page, at once. */
  about?: { name: string; description: string }
  /** What a new one starts with. */
  filters?: DestinationFilters
  /** Only for a saved one, where the switch acts at once. */
  toggle?: { run: (enabled: boolean) => void; isPending: boolean }
}

/** What starts it at the left, what it sends at the right. */
export function Editor({ template, saved, about, filters: first, toggle }: EditorProps) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const client = useQueryClient()
  const [start, setStart] = useState(() => draftOf(template, saved, first))
  const [draft, setDraft] = useState(start)
  /** For a new one. People may want to finish it first. */
  const [enabled, setEnabled] = useState(true)
  const [showMistakes, setShowMistakes] = useState(false)
  const box = useRef<HTMLDivElement>(null)
  const edit = (next: Partial<Draft>) => setDraft((before) => ({ ...before, ...next }))
  const editFilters = (filters: DestinationFilters) => {
    const toIssues = isOnlyIssues(filters)
    const isSwap = toIssues !== isOnlyIssues(draft.filters)
    edit({ filters, ...(isSwap && { texts: swapDefaults(template.inputs, draft.texts, toIssues) }) })
  }
  const isDirty = JSON.stringify(draft) !== JSON.stringify(start)
  const mistakes = findMistakes(template.inputs, draft.texts)
  const wrongMappings = findMappingMistakes(template.inputs, draft.mappings)
  const hasMistakes = Object.keys(mistakes).length + Object.keys(wrongMappings).length > 0
  const readContents = () => ({
    inputs: toInputs(template.inputs, draft.texts, saved?.inputs ?? null),
    mappings: toMappings(template.inputs, draft.mappings),
  })

  const save = useMutation({
    mutationFn: () => {
      const body = { ...readContents(), filters: completeFilters(draft.filters), masking: draft.masking }
      return saved
        ? updateDestination(teamId, saved.id, body)
        : createDestination(teamId, { ...body, name: about?.name ?? template.name, description: about?.description ?? '', template_id: template.id, enabled })
    },
    onSuccess: async (stored) => {
      const next = draftOf(template, stored)
      setDraft(next)
      setStart(next)
      client.setQueryData(destinationQuery(teamId, stored.id).queryKey, stored)
      await client.invalidateQueries({ queryKey: destinationKeys(teamId) })
      toast.success(saved ? 'Changes saved' : 'Destination created')
      if (!saved) {
        await navigate({ to: '/project/$teamId/destinations/$destinationId', params: { teamId, destinationId: stored.id }, search: {}, ignoreBlocker: true })
      }
    },
  })
  const status = saved ? saved.enabled : enabled
  return (
    <div ref={box}>
      <UnsavedGuard when={isDirty && !save.isPending} />
      <Form
        onSubmit={() => {
          setShowMistakes(hasMistakes)
          if (!hasMistakes) save.mutate()
        }}
        error={save.error}
      >
        <div className="grid items-start gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1.5fr)]">
          <div className="flex min-w-0 flex-col gap-4">
            <Panel title="Status">
              <Switch
                label="Enable destination"
                hint={status ? 'Events are sent as they come in.' : 'Nothing is sent. Events that come meanwhile are not sent later.'}
                checked={status}
                disabled={toggle?.isPending ?? false}
                onChange={(next) => (toggle ? toggle.run(next) : setEnabled(next))}
              />
            </Panel>
            <Panel title="Which events" description="An event is sent once, with its person as it was then.">
              <div className="flex flex-col gap-4">
                <FiltersEditor teamId={teamId} filters={draft.filters} onChange={editFilters} />
                <TriggerOptions masking={draft.masking} onChange={(masking) => edit({ masking })} />
              </div>
            </Panel>
            {!isOnlyIssues(draft.filters) && <Volume filters={draft.filters} masking={draft.masking} />}
          </div>
          <div className="flex min-w-0 flex-col gap-4">
            <Panel title={template.name} description={template.description}>
              <div className="flex flex-col gap-4">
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
            <MappingsEditor
              teamId={teamId}
              fields={template.inputs}
              texts={draft.texts}
              mappings={draft.mappings}
              filters={draft.filters}
              mistakes={showMistakes ? wrongMappings : {}}
              onChange={(mappings) => edit({ mappings })}
            />
            <TestPanel
              id={saved?.id}
              templateId={template.id}
              filters={draft.filters}
              read={() => {
                setShowMistakes(hasMistakes)
                // Boxes that must not be empty say so themselves.
                const isComplete = box.current?.querySelector('form')?.reportValidity() ?? true
                return hasMistakes || !isComplete ? null : readContents()
              }}
            />
          </div>
        </div>
        <div className="sticky bottom-0 z-10 flex flex-wrap justify-end gap-2 border-t border-line bg-page py-3">
          {isDirty && (
            <Button
              onClick={() => {
                setDraft(start)
                setShowMistakes(false)
                save.reset()
              }}
            >
              Clear changes
            </Button>
          )}
          <Button type="submit" variant="primary" loading={save.isPending} disabledReason={saved !== null && !isDirty ? 'There is nothing to save.' : undefined}>
            {saved ? 'Save' : 'Create destination'}
          </Button>
        </div>
      </Form>
    </div>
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
