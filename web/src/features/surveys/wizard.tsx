import { ArrowLeft, Check, SlidersHorizontal } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Input } from '@/components/field'
import { RadioGroup } from '@/components/radio-group'
import { Checkbox } from '@/components/switch'
import { cx } from '@/lib/cx'

import { CountField } from './count-field'
import type { EditorProps } from './editor-page'
import { type PartProps, PositionPicker, textOf, ThemePicker, ColourEditor, BehaviourEditor, IntroEditor, ThanksEditor } from './look-editor'
import { type Draft, statusOf } from './model'
import { type Stage, SurveyPreview } from './preview'
import { QuestionsEditor } from './question-editor'
import { STEPS, type Step } from './routes'
import { DeviceField, isPattern, LinkedFlag, TargetGroups, Triggers, UrlField } from './targeting-editor'

const LABELS: Record<Step, string> = { questions: 'Questions', where: 'Where', when: 'When', look: 'Look' }

/** A hosted page has a link, and no place or time where it shows by itself. */
const stepsOf = ({ type }: Pick<Draft, 'type'>): readonly Step[] => (type === 'external_survey' ? ['questions', 'look'] : STEPS)

/** Whether a new survey can go on from this step. */
function problemOf(draft: Draft, step: Step): string | null {
  if (draft.name.trim() === '') return 'Give the survey a name.'
  if (step === 'questions' && draft.questions.some(({ question }) => question.trim() === '')) return 'Each question needs a text.'
  if (step === 'where' && draft.conditions.urlMatchType?.endsWith('regex') && !isPattern(draft.conditions.url ?? '')) return 'The pattern of the address is not valid.'
  return null
}

interface WizardProps extends EditorProps {
  step: Step
  onStep: (step: Step) => void
}

/** One thing after the other: questions, where, when, look, and then launch. */
export function Wizard(props: WizardProps) {
  const { draft, onEdit, survey, step: wanted, onStep, isDirty, isSaving, error, onSave, onLaunch, onEditor, onBack } = props
  const [stage, setStage] = useState<Stage>(0)
  const steps = stepsOf(draft)
  const step = steps.includes(wanted) ? wanted : 'questions'
  const place = steps.indexOf(step)
  const problem = problemOf(draft, step)
  const isDraft = survey === null || statusOf(survey) === 'draft'
  const part = { draft, onEdit }
  const next = steps[place + 1]
  // The look is right as it is for most, so the launch is offered one step earlier as well.
  const canLaunch = isDraft && (next === undefined || step === 'when')
  return (
    <div className="flex min-h-[calc(100dvh-6rem)] flex-col">
      <title>{`${draft.name || 'New survey'} · Analytics`}</title>
      <h1 className="sr-only">{draft.name || 'New survey'}</h1>
      <header className="sticky top-0 z-20 -mx-1 flex flex-col gap-2 border-b border-line bg-page px-1 py-2">
        <div className="flex flex-wrap items-center gap-2">
          <Button variant="ghost" icon={<ArrowLeft size={14} aria-hidden />} onClick={onBack}>
            {survey ? 'Survey' : 'Templates'}
          </Button>
          <div className="min-w-48 flex-1">
            <Input aria-label="Name" placeholder="Name of the survey" value={draft.name} onValueChange={(name) => onEdit({ name })} />
          </div>
          <Button icon={<SlidersHorizontal size={14} aria-hidden />} onClick={() => onEditor('full')}>
            Full editor
          </Button>
        </div>
        <nav aria-label="Steps">
          <ol className="flex flex-wrap items-center gap-1">
            {steps.map((one, index) => (
              <li key={one} className="flex items-center gap-1">
                {index > 0 && <span aria-hidden className="h-px w-4 bg-line sm:w-8" />}
                <button
                  type="button"
                  aria-current={one === step ? 'step' : undefined}
                  // A step is not open before the ones ahead of it are fine.
                  disabled={index > place && problem !== null}
                  onClick={() => onStep(one)}
                  className="flex h-8 items-center gap-1.5 rounded-md px-2 text-muted hover:text-text disabled:opacity-50 aria-[current=step]:font-medium aria-[current=step]:text-text"
                >
                  <span
                    aria-hidden
                    className={cx(
                      'flex size-5 items-center justify-center rounded-full text-xs tabular-nums',
                      index < place ? 'bg-accent-soft text-accent' : one === step ? 'bg-accent text-surface' : 'bg-sunken',
                    )}
                  >
                    {index < place ? <Check size={12} /> : index + 1}
                  </span>
                  {LABELS[one]}
                </button>
              </li>
            ))}
          </ol>
        </nav>
      </header>
      <div className="grid flex-1 items-start gap-8 py-6 lg:grid-cols-5">
        <div className="flex min-w-0 flex-col gap-8 lg:col-span-3">
          {step === 'questions' && (
            <Questions {...part} stage={stage} onStage={setStage} />
          )}
          {step === 'where' && <Where {...part} linkedFlag={survey?.linked_flag ?? null} />}
          {step === 'when' && <When {...part} />}
          {step === 'look' && <Look {...part} />}
        </div>
        <div className="max-lg:order-first lg:sticky lg:top-28 lg:col-span-2">
          <SurveyPreview survey={draft} language={null} index={stage} onIndexChange={setStage} />
        </div>
      </div>
      <footer className="sticky bottom-0 z-10 -mx-1 flex flex-col gap-2 border-t border-line bg-page px-1 py-3">
        {error && <Banner tone="danger">{error.message}</Banner>}
        <div className="flex flex-wrap items-center gap-2">
          {place > 0 && (
            <Button onClick={() => onStep(steps[place - 1] ?? 'questions')}>
              Back
            </Button>
          )}
          <span role="status" className="min-w-0 flex-1 text-muted">
            {problem}
          </span>
          <Button disabled={problem !== null || (survey !== null && !isDirty)} loading={isSaving} onClick={onSave}>
            {isDraft ? 'Save as draft' : 'Save'}
          </Button>
          {next !== undefined && (
            <Button variant={step === 'when' && isDraft ? 'secondary' : 'primary'} disabled={problem !== null} onClick={() => onStep(next)}>
              {step === 'when' ? 'Customize the look' : 'Continue'}
            </Button>
          )}
          {canLaunch && (
            <Button variant="primary" disabled={problem !== null} loading={isSaving} onClick={onLaunch}>
              Launch survey
            </Button>
          )}
        </div>
      </footer>
    </div>
  )
}

/** One question of the guide, with a line of text below its title. */
function Section({ title, hint, children }: { title: string; hint?: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="flex flex-col gap-3">
      <div>
        <h2 className="text-base font-semibold">{title}</h2>
        {hint && <p className="text-muted">{hint}</p>}
      </div>
      {children}
    </section>
  )
}

function Questions({ draft, onEdit, stage, onStage }: PartProps & { stage: Stage; onStage: (stage: Stage) => void }) {
  return (
    <>
      <Section title="What do you want to ask?" hint="One or two questions get the most answers.">
        <IntroEditor draft={draft} onEdit={onEdit} />
        <QuestionsEditor
          questions={draft.questions}
          onChange={(questions) => onEdit({ questions })}
          selected={typeof stage === 'number' ? stage : null}
          onSelect={onStage}
        />
      </Section>
      <Section title="What do people see at the end?">
        <ThanksEditor draft={draft} onEdit={onEdit} />
      </Section>
    </>
  )
}

function Where(props: PartProps & { linkedFlag: Parameters<typeof LinkedFlag>[0]['linkedFlag'] }) {
  const { draft, onEdit } = props
  const { url, urlMatchType: _, ...rest } = draft.conditions
  const [isSpecific, setSpecific] = useState(Boolean(url))
  return (
    <>
      <Section title="Where should it show?" hint="The pages on which people can meet it.">
        <RadioGroup
          label="Pages"
          name="pages"
          value={isSpecific ? 'some' : 'all'}
          onChange={(next) => {
            setSpecific(next === 'some')
            if (next === 'all') onEdit({ conditions: rest })
          }}
          options={[
            { value: 'all', label: 'All pages', hint: 'Everywhere on your site or in your app.' },
            { value: 'some', label: 'Specific pages', hint: 'Only where the address fits.' },
          ]}
        />
        {isSpecific && <UrlField {...props} />}
        <DeviceField {...props} />
      </Section>
      <Section title="Who should see it?" hint="Without any choice, everybody does.">
        <LinkedFlag {...props} />
        <TargetGroups {...props} />
      </Section>
    </>
  )
}

const TIMES = [
  { days: null, label: 'Once' },
  { days: 365, label: 'Every year' },
  { days: 90, label: 'Every 3 months' },
  { days: 30, label: 'Every month' },
]
const USUAL_TIMES = 10

function When(props: PartProps) {
  const { draft, onEdit } = props
  const { conditions, appearance } = draft
  const edit = (change: Partial<Draft['conditions']>) => onEdit({ conditions: { ...conditions, ...change } })
  const triggers = (conditions.events?.values.length ?? 0) + (conditions.actions?.values.length ?? 0)
  const [byEvent, setByEvent] = useState(triggers > 0)
  const delay = typeof appearance.surveyPopupDelaySeconds === 'number' ? appearance.surveyPopupDelaySeconds : null
  const days = draft.schedule === 'recurring' ? draft.iteration_frequency_days : null
  const isEveryEvent = byEvent && conditions.events?.repeatedActivation === true
  const isUsual = draft.schedule !== 'always' && TIMES.some((time) => time.days === days)
  const wait = conditions.seenSurveyWaitPeriodInDays ?? null
  return (
    <>
      <Section title="When should it appear?">
        {draft.type === 'widget' ? (
          <p className="text-muted">When people click the button. The button itself is there as long as the conditions fit.</p>
        ) : (
          <RadioGroup
            label="It opens"
            name="trigger"
            value={byEvent ? 'event' : 'page'}
            onChange={(next) => {
              setByEvent(next === 'event')
              if (next === 'page') edit({ events: null, actions: null })
            }}
            options={[
              { value: 'page', label: 'On page load', hint: 'As soon as people are on a page that fits.' },
              { value: 'event', label: 'When an event is captured', hint: 'After something that people did.' },
            ]}
          />
        )}
        {byEvent && <Triggers {...props} />}
        {draft.type === 'popover' && (
          <div className="flex flex-wrap items-center gap-2">
            Then wait
            <div className="w-20">
              <CountField
                label="Seconds before it opens"
                hideLabel
                value={delay}
                onChange={(surveyPopupDelaySeconds) => onEdit({ appearance: { ...appearance, surveyPopupDelaySeconds } })}
              />
            </div>
            seconds before it opens.
          </div>
        )}
      </Section>
      <Section title="How often should one person see it?">
        {isEveryEvent ? (
          <p className="text-muted">Each time the event happens, as chosen above. Turn that off to set a schedule.</p>
        ) : (
          <>
            <div role="group" aria-label="How often" className="flex flex-wrap gap-1">
              {TIMES.map((time) => (
                <Button
                  key={time.label}
                  aria-pressed={isUsual && time.days === days}
                  variant={isUsual && time.days === days ? 'primary' : 'secondary'}
                  onClick={() =>
                    onEdit(
                      time.days === null
                        ? { schedule: 'once', iteration_count: null, iteration_frequency_days: null, repeat_until_stopped: false }
                        : {
                            schedule: 'recurring',
                            iteration_frequency_days: time.days,
                            ...(!draft.repeat_until_stopped && { iteration_count: draft.iteration_count ?? USUAL_TIMES }),
                          },
                    )
                  }
                >
                  {time.label}
                </Button>
              ))}
              {!isUsual && (
                <Button variant="primary" aria-pressed>
                  {draft.schedule === 'always' ? 'Every time it fits' : `Every ${days ?? 0} days`}
                </Button>
              )}
            </div>
            {draft.schedule === 'recurring' && !draft.repeat_until_stopped && (
              <div className="flex flex-wrap items-center gap-2">
                Show it up to
                <div className="w-20">
                  <CountField label="Times in all" hideLabel value={draft.iteration_count} onChange={(iteration_count) => onEdit({ iteration_count })} />
                </div>
                times in all.
              </div>
            )}
          </>
        )}
      </Section>
      <Section title="Limits">
        <div className="flex flex-wrap items-center gap-2">
          <Checkbox
            label="Not if they saw another survey in the last"
            checked={wait !== null}
            onChange={(on) => edit({ seenSurveyWaitPeriodInDays: on ? 30 : null })}
          />
          <div className="w-20">
            <CountField label="Days since another survey" hideLabel value={wait} onChange={(value) => edit({ seenSurveyWaitPeriodInDays: value })} />
          </div>
          days
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Checkbox label="Stop after" checked={draft.responses_limit !== null} onChange={(on) => onEdit({ responses_limit: on ? 100 : null })} />
          <div className="w-20">
            <CountField label="Responses until it stops" hideLabel value={draft.responses_limit} onChange={(limit) => onEdit({ responses_limit: limit })} />
          </div>
          responses
        </div>
      </Section>
    </>
  )
}

function Look({ draft, onEdit }: PartProps) {
  const [showColours, setShowColours] = useState(false)
  const edit = (change: Draft['appearance']) => onEdit({ appearance: { ...draft.appearance, ...change } })
  return (
    <>
      <Section title="How should it look?" hint="The full editor also has fonts, sizes and shadows.">
        <ThemePicker appearance={draft.appearance} onEdit={edit} />
        <div>
          <Button size="sm" variant="ghost" aria-expanded={showColours} onClick={() => setShowColours(!showColours)}>
            {showColours ? 'Hide single colours' : 'Change single colours'}
          </Button>
        </div>
        {showColours && <ColourEditor appearance={draft.appearance} onEdit={edit} />}
        {draft.type !== 'external_survey' && <PositionPicker type={draft.type} appearance={draft.appearance} onEdit={edit} />}
        <div className="max-w-xs">
          <label className="flex flex-col gap-1 font-medium">
            Text of the button
            <Input value={textOf(draft.appearance, 'submitButtonText')} onValueChange={(submitButtonText) => edit({ submitButtonText })} />
          </label>
        </div>
      </Section>
      <Section title="How does it behave?">
        <BehaviourEditor draft={draft} onEdit={onEdit} />
      </Section>
    </>
  )
}
