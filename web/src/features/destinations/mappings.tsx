import { ArrowRight, ChevronDown, ChevronRight, Ellipsis, Plus, RotateCcw } from 'lucide-react'
import { useState } from 'react'

import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Menu, MenuItem } from '@/components/menu'
import { Panel } from '@/components/page'
import { plural } from '@/lib/format'

import { type DestinationFilters, type Mapping, MAX_MAPPINGS, type TemplateInput } from './api'
import { completeFilters, Conditions, hasIssues, IssueEvents, Matchers, nameOf } from './filters'
import { findMistakes, InputField, type Texts, toInputs, toTexts } from './inputs'

/** A mapping while somebody changes it. Only the fields that differ have a text. */
export interface MappingDraft {
  /** To tell them apart while they move. Not sent. */
  key: number
  filters: DestinationFilters
  texts: Texts
}

/** The server refuses the others: whoever changes them could send a secret elsewhere. */
const mayDiffer = ({ key, secret }: TemplateInput) => !secret && key !== 'url'
const ownFields = (fields: readonly TemplateInput[], { texts }: MappingDraft) => fields.filter((field) => mayDiffer(field) && field.key in texts)

export const draftsOf = (fields: readonly TemplateInput[], mappings: readonly Mapping[]): MappingDraft[] =>
  mappings.map(({ filters, inputs }, key) => ({
    key,
    filters,
    texts: toTexts(
      fields.filter((field) => field.key in inputs),
      inputs,
    ),
  }))

export const toMappings = (fields: readonly TemplateInput[], drafts: readonly MappingDraft[]): Mapping[] =>
  drafts.map((draft) => ({ filters: completeFilters(draft.filters), inputs: toInputs(ownFields(fields, draft), draft.texts, null) }))

/** What is wrong, by the key of the mapping and then of the input. A closed one cannot say so by itself. */
export function findMappingMistakes(fields: readonly TemplateInput[], drafts: readonly MappingDraft[]): Record<number, Record<string, string>> {
  const found: Record<number, Record<string, string>> = {}
  for (const draft of drafts) {
    const own = ownFields(fields, draft)
    const mistakes = findMistakes(own, draft.texts)
    for (const { key, required } of own) {
      if (required && (draft.texts[key] ?? '').trim() === '') mistakes[key] = 'This must not be empty.'
    }
    if (Object.keys(mistakes).length > 0) found[draft.key] = mistakes
  }
  return found
}

/** Which events it is for, in a few words. */
export function describeEvents({ events = [], actions = [], properties = [] }: DestinationFilters): string {
  const names = [...events.map(({ id }) => nameOf(id)), ...actions.map(({ id, name }) => name ?? `Action ${id}`)]
  const conditions = properties.length > 0 ? ` with ${plural(properties.length, 'filter')}` : ''
  return (names.length > 0 ? names.join(', ') : 'All events') + conditions
}

interface MappingsEditorProps {
  teamId: number
  fields: readonly TemplateInput[]
  /** Those for all events, to start from. */
  texts: Texts
  mappings: readonly MappingDraft[]
  /** Of the destination. */
  filters: DestinationFilters
  mistakes: Record<number, Record<string, string>>
  onChange: (mappings: MappingDraft[]) => void
}

/** Other texts for some of the events. */
export function MappingsEditor({ teamId, fields, texts, mappings, filters, mistakes, onChange }: MappingsEditorProps) {
  const [open, setOpen] = useState<readonly number[]>(() => (mappings.length === 1 ? mappings.map(({ key }) => key) : []))
  const possible = fields.filter(mayDiffer)
  if (possible.length === 0) return null
  const nextKey = Math.max(-1, ...mappings.map(({ key }) => key)) + 1
  const isFull = mappings.length >= MAX_MAPPINGS
  const put = (at: number, draft: MappingDraft) => {
    onChange(mappings.toSpliced(at, 0, draft))
    setOpen((before) => [...before, draft.key])
  }
  const move = (from: number, to: number) => {
    const moved = mappings[from]
    if (moved) onChange(mappings.toSpliced(from, 1).toSpliced(to, 0, moved))
  }
  return (
    <Panel
      title="Mappings"
      description="Another content for some of the events. The first mapping that fits an event counts, and each event is sent once."
      actions={
        <Button
          size="sm"
          icon={<Plus size={14} aria-hidden />}
          disabledReason={isFull ? `There can be ${MAX_MAPPINGS} at most.` : undefined}
          onClick={() => {
            // Most people want another text, so the longest field is there from the start.
            const first = possible.find(({ type }) => type === 'text' || type === 'json') ?? possible[0]
            put(mappings.length, { key: nextKey, filters: {}, texts: first ? { [first.key]: texts[first.key] ?? '' } : {} })
          }}
        >
          Add mapping
        </Button>
      }
    >
      {mappings.length === 0 ? (
        <p className="text-muted">All events are sent with the content above.</p>
      ) : (
        <ol aria-label="Mappings" className="flex flex-col gap-2">
          {mappings.map((draft, index) => {
            const wrong = mistakes[draft.key] ?? {}
            const isOpen = open.includes(draft.key) || Object.keys(wrong).length > 0
            const own = ownFields(fields, draft)
            const name = `Mapping ${index + 1}`
            const change = (next: Partial<MappingDraft>) => onChange(mappings.with(index, { ...draft, ...next }))
            return (
              <li key={draft.key} className="min-w-0 rounded-md border border-line">
                <div className="flex items-center gap-1 px-1 py-1">
                  <button
                    type="button"
                    aria-expanded={isOpen}
                    className="flex min-w-0 flex-1 items-center gap-2 rounded-sm px-1 py-1 text-left hover:bg-sunken"
                    onClick={() => setOpen(isOpen ? open.filter((key) => key !== draft.key) : [...open, draft.key])}
                  >
                    {isOpen ? <ChevronDown size={14} aria-hidden className="shrink-0" /> : <ChevronRight size={14} aria-hidden className="shrink-0" />}
                    <span className="min-w-0 truncate font-medium">{describeEvents(completeFilters(draft.filters))}</span>
                    <ArrowRight size={14} aria-hidden className="shrink-0 text-muted" />
                    <span className="min-w-0 truncate text-muted">{own.length > 0 ? own.map(({ label }) => label).join(', ') : 'Same content'}</span>
                  </button>
                  <Menu align="end" trigger={<IconButton size="sm" label={`Actions for ${name}`} icon={<Ellipsis size={14} aria-hidden />} />}>
                    <MenuItem disabled={index === 0} onSelect={() => move(index, index - 1)}>
                      Move up
                    </MenuItem>
                    <MenuItem disabled={index === mappings.length - 1} onSelect={() => move(index, index + 1)}>
                      Move down
                    </MenuItem>
                    <MenuItem disabled={isFull} onSelect={() => put(index + 1, { ...draft, key: nextKey })}>
                      Duplicate
                    </MenuItem>
                    <MenuItem danger onSelect={() => onChange(mappings.toSpliced(index, 1))}>
                      Remove
                    </MenuItem>
                  </Menu>
                </div>
                {isOpen && (
                  <div role="group" aria-label={name} className="flex flex-col gap-4 border-t border-line p-3">
                    <Matchers
                      teamId={teamId}
                      filters={draft.filters}
                      onChange={(next) => change({ filters: next })}
                      label={`Events of ${name}`}
                      empty="It fits every event. Pick some to use it only for those."
                    />
                    {(hasIssues(filters) || hasIssues(draft.filters)) && <IssueEvents filters={draft.filters} onChange={(next) => change({ filters: next })} />}
                    <div className="flex flex-col gap-2">
                      <h3 className="font-medium">Filters</h3>
                      <Conditions teamId={teamId} filters={draft.filters} onChange={(next) => change({ filters: next })} />
                    </div>
                    {own.map((field) => (
                      <div key={field.key} className="flex flex-col items-start gap-1 *:first:w-full">
                        <InputField
                          field={field}
                          path={`mappings.${index}.inputs`}
                          text={draft.texts[field.key] ?? ''}
                          onChange={(text) => change({ texts: { ...draft.texts, [field.key]: text } })}
                          isSavedSecret={false}
                          error={wrong[field.key]}
                        />
                        <Button
                          size="sm"
                          variant="ghost"
                          icon={<RotateCcw size={12} aria-hidden />}
                          onClick={() => change({ texts: Object.fromEntries(Object.entries(draft.texts).filter(([key]) => key !== field.key)) })}
                        >
                          Same {field.label} as for all events
                        </Button>
                      </div>
                    ))}
                    {own.length === 0 && <Banner>Nothing differs yet. Choose below what these events get instead.</Banner>}
                    <div className="flex flex-wrap gap-2">
                      {possible
                        .filter((field) => !own.includes(field))
                        .map((field) => (
                          <Button
                            key={field.key}
                            size="sm"
                            icon={<Plus size={14} aria-hidden />}
                            onClick={() => change({ texts: { ...draft.texts, [field.key]: texts[field.key] ?? '' } })}
                          >
                            Another {field.label}
                          </Button>
                        ))}
                    </div>
                  </div>
                )}
              </li>
            )
          })}
        </ol>
      )}
    </Panel>
  )
}
