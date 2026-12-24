import { Plus, X } from 'lucide-react'
import { type ReactNode, useId, useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Input } from '@/components/field'
import { FilterBar } from '@/components/filter-bar'
import { EventPicker } from '@/components/series/event-picker'

import { type ActionStep, AUTOCAPTURE, type Matching } from './api'
import { EventHealth } from './event-health'
import { Segmented } from './segmented'
import {
  filtersOf,
  matchingOf,
  PAGEVIEW,
  SCREEN,
  type ScreenMatching,
  screenOf,
  type StepType,
  typeOf,
  withField,
  withFilters,
  withScreen,
  withType,
} from './steps'

const TYPES: { value: StepType; label: string }[] = [
  { value: PAGEVIEW, label: 'Pageview' },
  { value: AUTOCAPTURE, label: 'Autocapture' },
  { value: SCREEN, label: 'Mobile screen' },
  { value: 'event', label: 'Other events' },
]
const MATCHING: { value: Matching; label: string }[] = [
  { value: 'exact', label: 'matches exactly' },
  { value: 'regex', label: 'matches regex' },
  { value: 'contains', label: 'contains' },
]
const SCREEN_MATCHING: { value: ScreenMatching; label: string }[] = [
  { value: 'exact', label: 'matches exactly' },
  { value: 'regex', label: 'matches regex' },
  { value: 'icontains', label: 'contains' },
]

interface StepsEditorProps {
  teamId: number
  steps: readonly ActionStep[]
  onChange: (steps: ActionStep[]) => void
}

/** The ways in which an event can match, two beside each other. One of them is enough. */
export function StepsEditor({ teamId, steps, onChange }: StepsEditorProps) {
  return (
    <div className="@container">
      <ol className="grid gap-5 @4xl:grid-cols-2">
        {steps.map((step, index) => (
          <li key={index} aria-label={`Match group ${index + 1}`} className="relative min-w-0 rounded-md border border-line p-3">
            {index > 0 && (
              // On the line between two groups: above it, or beside it when there are two in a row.
              <span
                aria-hidden
                className={
                  index % 2 === 1
                    ? 'absolute -top-4 left-1/2 -translate-x-1/2 @4xl:top-1/2 @4xl:-left-2.5 @4xl:-translate-y-1/2'
                    : 'absolute -top-4 left-1/2 -translate-x-1/2'
                }
              >
                <Operand>OR</Operand>
              </span>
            )}
            <div className="mb-4 flex min-h-7 items-center gap-2">
              <span className="font-semibold">Match Group #{index + 1}</span>
              <EventHealth event={step.event} />
              {steps.length > 1 && (
                <span className="ml-auto">
                  <IconButton
                    label={`Remove match group ${index + 1}`}
                    size="sm"
                    icon={<X size={14} aria-hidden />}
                    onClick={() => onChange(steps.toSpliced(index, 1))}
                  />
                </span>
              )}
            </div>
            <StepEditor teamId={teamId} step={step} onChange={(next) => onChange(steps.with(index, next))} />
          </li>
        ))}
        <li className="flex min-h-16 [&>button]:h-full [&>button]:w-full">
          <Button icon={<Plus size={14} aria-hidden />} onClick={() => onChange([...steps, { event: PAGEVIEW }])}>
            Add match group
          </Button>
        </li>
      </ol>
    </div>
  )
}

const Operand = ({ children }: { children: string }) => (
  <span className="rounded-sm border border-line bg-surface px-1 text-xs font-medium text-muted">{children}</span>
)
const And = () => (
  <div className="flex justify-center">
    <Operand>AND</Operand>
  </div>
)

function Option({ label, extra, caption, children }: { label: string; extra?: ReactNode; caption?: ReactNode; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <div className="flex flex-wrap items-center justify-between gap-1">
        <span aria-hidden className="font-medium">
          {label}
        </span>
        {extra}
      </div>
      {caption && <p className="text-xs text-muted">{caption}</p>}
      {children}
    </div>
  )
}

interface StepEditorProps {
  teamId: number
  step: ActionStep
  onChange: (step: ActionStep) => void
}

function StepEditor({ teamId, step, onChange }: StepEditorProps) {
  const type = typeOf(step)
  const box = (field: 'text' | 'href' | 'url' | 'selector' | 'tag_name', label: string, mono = false) => (
    <Input
      type="search"
      mono={mono}
      aria-label={label}
      placeholder="Specify a value to match on this"
      value={step[field] ?? ''}
      onValueChange={(value) => onChange(withField(step, field, value))}
    />
  )
  const compare = (field: 'text' | 'href' | 'url', label: string) => (
    <Segmented
      size="sm"
      label={`${label}: how to compare`}
      options={MATCHING}
      value={matchingOf(step, field)}
      onChange={(matching) => onChange({ ...step, [`${field}_matching`]: matching })}
    />
  )
  const url = (label: string, caption?: string) => (
    <Option label={label} extra={compare('url', label)} caption={caption}>
      {box('url', label)}
      {matchingOf(step, 'url') === 'contains' && (
        <p className="text-xs text-muted">
          Use <code>%</code> for wildcard, for example: <code>/user/%/edit</code>.
        </p>
      )}
      {matchingOf(step, 'url') === 'regex' && <p className="text-xs text-muted">RE2 syntax applies.</p>}
    </Option>
  )
  return (
    <div className="flex flex-col gap-4">
      <Segmented wide label="Type" options={TYPES} value={type} onChange={(next) => next !== type && onChange(withType(step, next))} />
      {type === AUTOCAPTURE && (
        <>
          <Option label="Element text" extra={compare('text', 'Element text')}>
            {box('text', 'Element text')}
          </Option>
          <And />
          <Option
            label="Element link target"
            extra={compare('href', 'Element link target')}
            caption={
              <>
                Filtering by the <code>href</code> attribute. Only <code>{'<a/>'}</code> elements will be matched.
              </>
            }
          >
            {box('href', 'Element link target')}
          </Option>
          {step.tag_name && (
            <>
              <And />
              <Option label="Element matches tag name" caption="The HTML selector below can do the same. This field goes away when it is cleared.">
                {box('tag_name', 'Element matches tag name', true)}
              </Option>
            </>
          )}
          <And />
          <Option
            label="Element matches HTML selector"
            caption={
              <>
                The selector can be a tag name, class, HTML attribute, or all of those combined. Example: <code>button[data-attr=&quot;signup&quot;]</code>.
              </>
            }
          >
            {box('selector', 'Element matches HTML selector', true)}
          </Option>
          <And />
          {url('Page URL', 'The page on which the interaction occurred.')}
        </>
      )}
      {type === PAGEVIEW && url('URL')}
      {type === SCREEN && <ScreenName step={step} onChange={onChange} />}
      {type === 'event' && (
        <Option label="Event name">
          <EventPicker
            teamId={teamId}
            onlyEvents
            aria-label="Event name"
            value={{ type: 'event', event: step.event || null }}
            onChange={(entity) => entity.type === 'event' && onChange({ ...step, event: entity.event })}
          />
        </Option>
      )}
      {/* Older actions can have an address together with any event. It counts, so it has to be in sight. */}
      {type === 'event' && step.url && url('Page URL')}
      <Option label="Filters">
        <FilterBar
          groups={['event_properties', 'person_properties', 'elements', 'cohorts', 'group_properties', 'sql']}
          filters={filtersOf(step)}
          onChange={(filters) => onChange(withFilters(step, filters))}
          {...(step.event && { eventNames: [step.event] })}
        />
      </Option>
    </div>
  )
}

function ScreenName({ step, onChange }: { step: ActionStep; onChange: (step: ActionStep) => void }) {
  const { names, matching: saved } = screenOf(step)
  // Without a name there is no filter that could keep it.
  const [matching, setMatching] = useState(saved)
  const hint = useId()
  return (
    <Option
      label="Screen name"
      extra={
        <Segmented
          size="sm"
          label="Screen name: how to compare"
          options={SCREEN_MATCHING}
          value={matching}
          onChange={(next) => {
            setMatching(next)
            onChange(withScreen(step, next === 'exact' ? names : names.slice(0, 1), next))
          }}
        />
      }
    >
      {matching === 'exact' ? (
        <MultiCombobox
          aria-label="Screen name"
          allowCustom
          placeholder="e.g. HomeScreen, Settings"
          options={names.map((name) => ({ value: name, label: name }))}
          values={names}
          onChange={(next) => onChange(withScreen(step, next, matching))}
        />
      ) : (
        <Input
          type="search"
          aria-label="Screen name"
          aria-describedby={hint}
          placeholder="e.g. HomeScreen"
          value={names[0] ?? ''}
          onValueChange={(name) => onChange(withScreen(step, [name], matching))}
        />
      )}
      <p id={hint} className="text-xs text-muted">
        Matches the property $screen_name of the events that the mobile SDKs send.
      </p>
    </Option>
  )
}
