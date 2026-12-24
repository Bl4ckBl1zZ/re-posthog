import { Info, Save, Undo2 } from 'lucide-react'
import { useState } from 'react'

import { Button } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { Input, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { Tabs } from '@/components/tabs'

import { AddFilter } from './add-filter'
import { type Change, type Chip, chipsOf, ChipView, LengthEditor } from './chips'
import { addFilters, cleared, type Filters } from './filters'
import { MissingNote, type Saved, SavedTable, SaveDialog, useSaveFilter, isEdited } from './saved-filters'
import { type Template, TEMPLATES } from './templates'

export type PanelTab = 'filters' | 'saved' | 'templates'

interface FilterPanelProps {
  tab: PanelTab
  onTab: (tab: PanelTab) => void
  filters: Filters
  /** What counts for test users, if nobody has chosen. */
  hidesTests: boolean
  /** Changes some of the filters. */
  onChange: Change
  /** Takes these and no others. */
  onReplace: (filters: Filters, savedId?: string) => void
  saved: Saved | undefined
  personName?: string | undefined
  onClose: () => void
}

/** All about the filters, in the place of the player. Every change counts at once. */
export function FilterPanel(props: FilterPanelProps) {
  const { tab, onTab, saved, onReplace, filters, onClose } = props
  return (
    <section aria-label="Filters" className="h-full min-h-0 overflow-y-auto rounded-lg border border-line bg-surface px-4 pb-4">
      <Tabs<PanelTab>
        label="Filters"
        value={tab}
        onChange={onTab}
        tabs={[
          { value: 'filters', label: 'Filters', content: <FiltersTab {...props} /> },
          {
            value: 'saved',
            label: 'Saved filters',
            content: (
              <SavedTable
                current={saved?.playlist.short_id}
                onOpen={({ playlist, search }) => {
                  onReplace(search, playlist.short_id)
                  onTab('filters')
                }}
              />
            ),
          },
          {
            value: 'templates',
            label: 'Templates',
            content: (
              <Templates
                onUse={(change) => {
                  onReplace(addFilters({}, { ...cleared(filters), ...change }))
                  onClose()
                }}
              />
            ),
          },
        ]}
      />
    </section>
  )
}

function FiltersTab({ filters, hidesTests, onChange, onReplace, saved, personName, onClose }: FilterPanelProps) {
  const [isSaving, setIsSaving] = useState(false)
  const { update } = useSaveFilter()
  const chips: Chip[] = chipsOf(filters, { person: personName }).filter(({ key }) => key !== 'length')
  const isChanged = saved !== undefined && isEdited(saved, filters)
  return (
    <div className="flex flex-col gap-4">
      {saved && (
        <div className="flex flex-wrap items-center gap-2 rounded-md border border-line p-2">
          <SavedName key={saved.playlist.short_id} saved={saved} onRename={(name) => update.mutate({ id: saved.playlist.short_id, name })} />
          {isChanged && (
            <>
              <span className="flex-1" />
              <Button size="sm" icon={<Undo2 size={14} aria-hidden />} onClick={() => onReplace(saved.search, saved.playlist.short_id)}>
                Discard changes
              </Button>
              <Button size="sm" variant="primary" loading={update.isPending} onClick={() => update.mutate({ id: saved.playlist.short_id, filters: { ...filters, withoutTests: hidesTests } })}>
                Save changes to “{saved.playlist.name || 'the filter'}”
              </Button>
            </>
          )}
        </div>
      )}
      {saved && !isChanged && <MissingNote missing={saved.missing} />}
      <div className="flex flex-wrap items-center gap-3">
        <span className="flex items-center gap-2">
          Match
          <Select
            inline
            aria-label="Match"
            value={filters.match === 'any' ? 'any' : 'all'}
            options={[
              { value: 'all', label: 'all' },
              { value: 'any', label: 'any' },
            ]}
            onChange={(next) => onChange({ match: next === 'any' ? 'any' : undefined })}
          />
          filters
        </span>
        <span className="flex-1" />
        <Switch label="Leave out internal and test users" checked={hidesTests} onChange={(next) => onChange({ withoutTests: next })} />
      </div>
      <div>
        <AddFilter filters={filters} onChange={onChange} />
      </div>
      <section aria-label="Applied filters" className="flex flex-col gap-3 rounded-md border border-line p-3">
        <h2 className="font-medium">Applied filters</h2>
        <div className="flex flex-wrap items-center gap-3">
          <DateRangePicker
            value={{ date_from: filters.from ?? '-3d', date_to: filters.to ?? null }}
            onChange={({ date_from, date_to }) => onChange({ from: date_from ?? 'all', to: date_to ?? undefined })}
          />
          <LengthEditor key={`${filters.min} ${filters.max} ${filters.active}`} filters={filters} onChange={onChange} />
        </div>
        {chips.length > 0 && (
          <div className="flex flex-wrap items-center gap-1.5">
            {chips.map((chip) => (
              <ChipView key={chip.key} chip={chip} onChange={onChange} />
            ))}
          </div>
        )}
        {(filters.properties?.length ?? 0) + (filters.event_filters?.length ?? 0) > 0 && (
          <p className="flex items-start gap-1.5 text-xs text-muted">
            <Info size={12} className="mt-0.5 shrink-0" aria-hidden />
            There is an event in the session for each of them. One that excludes, such as “is not”, fits if no event has it.
          </p>
        )}
      </section>
      <div className="flex flex-wrap items-center gap-2">
        <Button onClick={() => onReplace(cleared(filters))}>Reset filters</Button>
        <Button icon={<Save size={14} aria-hidden />} onClick={() => setIsSaving(true)}>
          Save as new filter
        </Button>
        <span className="flex-1" />
        <Button onClick={onClose}>Close filters</Button>
      </div>
      <SaveDialog open={isSaving} onClose={() => setIsSaving(false)} filters={{ ...filters, withoutTests: hidesTests }} onSaved={({ short_id }) => onReplace({ ...filters, withoutTests: hidesTests }, short_id)} />
    </div>
  )
}

/** The name of a saved filter, which is changed in its place. */
function SavedName({ saved, onRename }: { saved: Saved; onRename: (name: string) => void }) {
  const { name } = saved.playlist
  const [text, setText] = useState(name)
  const save = () => {
    const next = text.trim()
    if (next === '') setText(name)
    else if (next !== name) onRename(next)
  }
  return (
    <div className="w-72 max-w-full">
      <Input
        aria-label="Name of the saved filter"
        value={text}
        maxLength={400}
        onValueChange={setText}
        onBlur={save}
        onKeyDown={(event) => {
          if (event.key === 'Enter') event.currentTarget.blur()
          if (event.key === 'Escape') setText(name)
        }}
      />
    </div>
  )
}

function Templates({ onUse }: { onUse: (change: Partial<Filters>) => void }) {
  const [open, setOpen] = useState<string | null>(null)
  return (
    <ul className="grid gap-3 sm:grid-cols-2 2xl:grid-cols-3">
      {TEMPLATES.map((template) => (
        <li key={template.key} className="flex flex-col gap-2 rounded-lg border border-line p-3">
          <h3 className="font-semibold">{template.name}</h3>
          <p className="text-muted">{template.description}</p>
          {open === template.key ? (
            <TemplateForm template={template} onUse={onUse} />
          ) : (
            <div className="mt-auto">
              <Button size="sm" onClick={() => (template.fields.length === 0 ? onUse(template.toFilters({})) : setOpen(template.key))}>
                {template.fields.length === 0 ? 'Show recordings' : 'Use this template'}
              </Button>
            </div>
          )}
        </li>
      ))}
    </ul>
  )
}

function TemplateForm({ template, onUse }: { template: Template; onUse: (change: Partial<Filters>) => void }) {
  return (
    <Form<Record<string, string>> onSubmit={(answers) => onUse(template.toFilters(answers))}>
      {template.fields.map(({ key, label, placeholder }, index) => (
        <TextField key={key} name={key} label={label} placeholder={placeholder} required autoFocus={index === 0} autoComplete="off" />
      ))}
      <div>
        <Button size="sm" type="submit" variant="primary">
          Show recordings
        </Button>
      </div>
    </Form>
  )
}
