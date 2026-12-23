import { Plus, X } from 'lucide-react'

import { Button, IconButton } from '@/components/button'
import { Field, Input } from '@/components/field'
import { PropertyFilterEditor } from '@/components/property-filter'
import { Select } from '@/components/select'
import { EventPicker } from '@/components/series/event-picker'

import { type ActionStep, AUTOCAPTURE, type Matching } from './api'

const MATCHING: { value: Matching; label: string }[] = [
  { value: 'exact', label: 'is' },
  { value: 'contains', label: 'contains' },
  { value: 'regex', label: 'matches regex' },
]

interface StepsEditorProps {
  teamId: number
  steps: readonly ActionStep[]
  onChange: (steps: ActionStep[]) => void
}

/** The ways in which an event can match. One of them is enough. */
export function StepsEditor({ teamId, steps, onChange }: StepsEditorProps) {
  return (
    <div className="flex flex-col items-start gap-3">
      <ol className="flex w-full flex-col gap-3">
        {steps.map((step, index) => (
          <li key={index} aria-label={`Match group ${index + 1}`} className="rounded-md border border-line p-3">
            <div className="mb-2 flex items-center justify-between">
              <span className="text-xs font-medium text-muted">{index === 0 ? 'Events that match' : 'or match'}</span>
              <IconButton
                label={`Remove match group ${index + 1}`}
                size="sm"
                icon={<X size={14} aria-hidden />}
                onClick={() => onChange(steps.toSpliced(index, 1))}
              />
            </div>
            <StepEditor teamId={teamId} step={step} onChange={(next) => onChange(steps.with(index, next))} />
          </li>
        ))}
      </ol>
      <Button
        size="sm"
        icon={<Plus size={14} aria-hidden />}
        onClick={() => onChange([...steps, { event: '$pageview' }])}
      >
        {steps.length === 0 ? 'Add events' : 'Add another way to match'}
      </Button>
    </div>
  )
}

interface StepEditorProps {
  teamId: number
  step: ActionStep
  onChange: (step: ActionStep) => void
}

function StepEditor({ teamId, step, onChange }: StepEditorProps) {
  const isClick = step.event === AUTOCAPTURE
  const edit = (change: Partial<ActionStep>) => onChange({ ...step, ...change })
  const text = (key: 'text' | 'href' | 'url', label: string, placeholder: string, usual: Matching) => (
    <Field label={label}>
      <div className="grid grid-cols-[auto_1fr] gap-1.5">
        <Select
          inline
          aria-label={`${label}: how to compare`}
          options={MATCHING}
          value={step[`${key}_matching`] ?? usual}
          onChange={(matching) => edit({ [`${key}_matching`]: matching })}
        />
        <Input
          aria-label={label}
          value={step[key] ?? ''}
          placeholder={placeholder}
          onValueChange={(value) => edit({ [key]: value, [`${key}_matching`]: step[`${key}_matching`] ?? usual })}
        />
      </div>
    </Field>
  )
  return (
    <div className="flex flex-col gap-3">
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label="Event">
          <EventPicker
            teamId={teamId}
            onlyEvents
            aria-label="Event"
            value={{ type: 'event', event: step.event || null }}
            onChange={(entity) => {
              if (entity.type !== 'event') return
              if (entity.event === AUTOCAPTURE) return edit({ event: AUTOCAPTURE })
              // The server leaves these out for other events, so they must not look as if they count.
              const { selector: _s, tag_name: _t, text: _x, text_matching: _m, ...rest } = step
              const { href: _h, href_matching: _n, ...kept } = rest
              onChange({ ...kept, event: entity.event })
            }}
          />
        </Field>
        {text('url', 'URL of the page', '/checkout', 'contains')}
      </div>
      {isClick && (
        <div className="grid gap-3 sm:grid-cols-2">
          {text('text', 'Text of the element', 'Buy now', 'exact')}
          {text('href', 'Address of the link', 'https://example.com/pricing', 'exact')}
          <Field label="CSS selector" hint="Such as form > button.primary">
            <Input mono value={step.selector ?? ''} onValueChange={(selector) => edit({ selector })} />
          </Field>
          <Field label="Tag" hint="Such as a, button or input">
            <Input mono value={step.tag_name ?? ''} onValueChange={(tag_name) => edit({ tag_name })} />
          </Field>
        </div>
      )}
      <PropertyFilterEditor
        teamId={teamId}
        filters={step.properties ?? []}
        onChange={(properties) => edit({ properties })}
      />
    </div>
  )
}
