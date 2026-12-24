import { Field, Input, TextField } from '@/components/field'
import { RadioGroup } from '@/components/radio-group'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { cx } from '@/lib/cx'

import { CountField } from './count-field'
import { type Appearance, DEFAULT_LOOK, type Draft, type SurveyType, type Theme, themeOf, THEMES } from './model'

export interface PartProps {
  draft: Draft
  onEdit: (change: Partial<Draft>) => void
}

interface LookProps {
  type: SurveyType
  appearance: Appearance
  onEdit: (change: Appearance) => void
}

export const textOf = (appearance: Appearance, name: string) => {
  const value = appearance[name]
  return typeof value === 'string' ? value : ''
}

/** Ready sets of colours, each drawn as a small survey. */
export function ThemePicker({ appearance, onEdit }: Pick<LookProps, 'appearance' | 'onEdit'>) {
  const current = themeOf(appearance)?.id
  return (
    <fieldset>
      <legend className="mb-2 font-medium">Theme</legend>
      <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
        {THEMES.map((theme) => (
          <button
            key={theme.id}
            type="button"
            aria-pressed={theme.id === current}
            onClick={() => onEdit(theme.look)}
            className="flex flex-col gap-1.5 rounded-md border border-line p-1.5 text-left text-xs hover:border-control aria-pressed:border-accent aria-pressed:outline-1 aria-pressed:outline-accent"
          >
            <Swatch look={theme.look} />
            {theme.name}
          </button>
        ))}
      </div>
    </fieldset>
  )
}

function Swatch({ look }: { look: Theme['look'] }) {
  const colour = (name: string, fallback = 'transparent') => textOf(look, name) || fallback
  return (
    <span aria-hidden className="flex h-12 flex-col justify-between rounded-sm border p-1.5" style={{ backgroundColor: colour('backgroundColor'), borderColor: colour('borderColor') }}>
      <span className="h-1 w-3/4 rounded-full" style={{ backgroundColor: colour('textColor', '#000000') }} />
      <span className="flex gap-0.5">
        {[0, 1, 2].map((place) => (
          <span key={place} className="h-2 flex-1 rounded-xs" style={{ backgroundColor: colour(place === 2 ? 'ratingButtonActiveColor' : 'ratingButtonColor') }} />
        ))}
      </span>
      <span className="h-2 rounded-xs" style={{ backgroundColor: colour('submitButtonColor') }} />
    </span>
  )
}

const POSITIONS = [
  { value: 'top_left', label: 'Top left' },
  { value: 'top_center', label: 'Top centre' },
  { value: 'top_right', label: 'Top right' },
  { value: 'middle_left', label: 'Middle left' },
  { value: 'middle_center', label: 'Middle' },
  { value: 'middle_right', label: 'Middle right' },
  { value: 'left', label: 'Bottom left' },
  { value: 'center', label: 'Bottom centre' },
  { value: 'right', label: 'Bottom right' },
]

export function PositionPicker({ type, appearance, onEdit }: LookProps) {
  const isButton = type === 'widget'
  const position = textOf(appearance, 'position') || 'right'
  // A survey can only stand beside a button that the page has itself.
  const canFollow = isButton && textOf(appearance, 'widgetType') === 'selector'
  return (
    <div className="flex flex-col gap-2">
      <span className="font-medium">Position</span>
      <div role="group" aria-label="Position" className="grid w-36 grid-cols-3 gap-1 rounded-md border border-line p-1">
        {POSITIONS.map(({ value, label }) => (
          <button
            key={value}
            type="button"
            title={label}
            aria-label={label}
            aria-pressed={position === value}
            onClick={() => onEdit({ position: value })}
            className={cx(
              'flex h-7 rounded-sm bg-sunken p-1 hover:bg-line aria-pressed:bg-accent-soft',
              value.includes('center') ? 'justify-center' : value.includes('left') ? 'justify-start' : 'justify-end',
              value.startsWith('top') ? 'items-start' : value.startsWith('middle') ? 'items-center' : 'items-end',
            )}
          >
            <span aria-hidden className={cx('h-2 w-3 rounded-xs', position === value ? 'bg-accent' : 'bg-muted')} />
          </button>
        ))}
      </div>
      {canFollow && (
        <Switch
          label="Beside the element that opens it"
          checked={position === 'next_to_trigger'}
          onChange={(on) => onEdit({ position: on ? 'next_to_trigger' : 'right' })}
        />
      )}
    </div>
  )
}

const COLOURS: [name: string, label: string, usual: string][] = [
  ['backgroundColor', 'Survey background', DEFAULT_LOOK.backgroundColor],
  ['textColor', 'Question text', ''],
  ['borderColor', 'Border', DEFAULT_LOOK.borderColor],
  ['inputBackground', 'Input background', '#ffffff'],
  ['inputTextColor', 'Input text', ''],
  ['ratingButtonColor', 'Rating', DEFAULT_LOOK.ratingButtonColor],
  ['ratingButtonActiveColor', 'Selected rating', DEFAULT_LOOK.ratingButtonActiveColor],
  ['submitButtonColor', 'Button background', DEFAULT_LOOK.submitButtonColor],
  ['submitButtonTextColor', 'Button text', ''],
]

export function ColourEditor({ appearance, onEdit }: Pick<LookProps, 'appearance' | 'onEdit'>) {
  return (
    <fieldset>
      <legend className="mb-2 font-medium">Colours</legend>
      <div className="grid gap-4 sm:grid-cols-2">
        {COLOURS.map(([name, label, usual]) => (
          <Colour
            key={name}
            label={label}
            value={textOf(appearance, name) || usual}
            canBeEmpty={usual === ''}
            onChange={(value) => onEdit({ [name]: value })}
          />
        ))}
      </div>
    </fieldset>
  )
}

const FONTS = [
  { value: 'inherit', label: 'The one of the page' },
  ...['system-ui', 'Arial', 'Helvetica', 'Verdana', 'Tahoma', 'Trebuchet MS', 'Georgia', 'Times New Roman', 'Courier New'].map((font) => ({ value: font, label: font })),
]

/** Theme, colours, sizes and the text of the button. */
export function LookEditor({ type, appearance, onEdit }: LookProps) {
  const text = (name: string) => textOf(appearance, name)
  const size = (name: string, label: string, placeholder: string, hint?: string) => (
    <TextField label={label} placeholder={placeholder} {...(hint !== undefined && { hint })} value={text(name)} onValueChange={(value) => onEdit({ [name]: value })} />
  )
  return (
    <div className="flex flex-col gap-5">
      <ThemePicker appearance={appearance} onEdit={onEdit} />
      <ColourEditor appearance={appearance} onEdit={onEdit} />
      <fieldset>
        <legend className="mb-2 font-medium">Layout</legend>
        <div className="grid gap-4 sm:grid-cols-2">
          {type !== 'external_survey' && <PositionPicker type={type} appearance={appearance} onEdit={onEdit} />}
          <div className="flex flex-col gap-4">
            <Field label="Font">
              <Select options={FONTS} value={text('fontFamily') || 'inherit'} onChange={(fontFamily) => onEdit({ fontFamily })} />
            </Field>
            {size('maxWidth', 'Width', '300px')}
          </div>
          {size('boxPadding', 'Padding', '20px 24px')}
          {size('borderRadius', 'Rounded corners', '10px')}
          {size('boxShadow', 'Shadow', '0 4px 12px rgba(0, 0, 0, 0.15)')}
          {type !== 'external_survey' && size('zIndex', 'Layer', '2147482647', 'The z-index: higher ones lie on top of the page.')}
        </div>
      </fieldset>
      <fieldset>
        <legend className="mb-2 font-medium">Texts</legend>
        <div className="grid gap-4 sm:grid-cols-2">
          <TextField label="Text of the button" value={text('submitButtonText')} onValueChange={(submitButtonText) => onEdit({ submitButtonText })} />
          <TextField label="Placeholder of open questions" value={text('placeholder')} onValueChange={(placeholder) => onEdit({ placeholder })} />
        </div>
      </fieldset>
      <Switch label="Hide “Survey by PostHog”" checked={appearance.whiteLabel === true} onChange={(whiteLabel) => onEdit({ whiteLabel })} />
    </div>
  )
}

/** A colour, by eye or as any CSS colour. */
export function Colour({ label, value, onChange, canBeEmpty = false }: { label: string; value: string; onChange: (value: string) => void; canBeEmpty?: boolean }) {
  const isHex = /^#[\da-f]{6}$/i.test(value)
  return (
    <Field label={label} hint={canBeEmpty ? 'Empty takes black or white, whichever is easier to read.' : undefined}>
      <div className="flex items-center gap-2">
        <input
          type="color"
          aria-label={`Pick: ${label}`}
          value={isHex ? value : '#000000'}
          onChange={(event) => onChange(event.target.value)}
          className="h-8 w-10 shrink-0 rounded-md border border-control bg-surface p-1"
        />
        <Input mono value={value} onValueChange={onChange} {...(canBeEmpty && { placeholder: 'Automatic' })} />
      </div>
    </Field>
  )
}

/** Where people meet it, and the button that opens it. */
export function ModeEditor({ draft, onEdit }: PartProps) {
  const { appearance, type } = draft
  const edit = (change: Appearance) => onEdit({ appearance: { ...appearance, ...change } })
  const text = (name: string) => textOf(appearance, name)
  return (
    <div className="flex flex-col gap-5">
      <RadioGroup
        label="Shown as"
        name="type"
        value={type}
        onChange={(next) =>
          onEdit({
            type: next,
            // A page knows nothing about who opens it, so nothing can be asked for.
            ...(next === 'external_survey' && { conditions: {}, linked_flag_id: null, targeting: null }),
            ...(next === 'widget' &&
              !appearance.widgetType && {
                appearance: { ...appearance, widgetType: 'tab', widgetLabel: 'Feedback', widgetColor: '#000000' },
              }),
          })
        }
        options={[
          { value: 'popover', label: 'Popover', hint: 'Opens by itself when the conditions fit.' },
          { value: 'widget', label: 'Feedback button', hint: 'Opens when people click a button on the page.' },
          { value: 'external_survey', label: 'Hosted page', hint: 'Anybody with the link can answer.' },
          { value: 'api', label: 'API', hint: 'Your own code shows it and sends the answers.' },
        ]}
      />
      {type === 'external_survey' && (
        <Switch
          label="Other sites can show it inside their pages"
          checked={draft.enable_iframe_embedding}
          onChange={(on) => onEdit({ enable_iframe_embedding: on })}
        />
      )}
      {type === 'widget' && (
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Button">
            <Select
              options={[
                { value: 'tab', label: 'A tab at the edge' },
                { value: 'selector', label: 'An element of the page' },
              ]}
              value={text('widgetType') || 'tab'}
              onChange={(widgetType) => edit({ widgetType })}
            />
          </Field>
          {text('widgetType') === 'selector' ? (
            <TextField label="CSS selector" mono value={text('widgetSelector')} onValueChange={(widgetSelector) => edit({ widgetSelector })} />
          ) : (
            <>
              <Field label="Edge of the tab">
                <Select
                  options={[
                    { value: 'right', label: 'Right' },
                    { value: 'left', label: 'Left' },
                    { value: 'top', label: 'Top' },
                    { value: 'bottom', label: 'Bottom' },
                  ]}
                  value={text('tabPosition') || 'right'}
                  onChange={(tabPosition) => edit({ tabPosition })}
                />
              </Field>
              <TextField label="Label" value={text('widgetLabel')} onValueChange={(widgetLabel) => edit({ widgetLabel })} />
              <Colour label="Colour" value={text('widgetColor') || '#000000'} onChange={(widgetColor) => edit({ widgetColor })} />
            </>
          )}
        </div>
      )}
    </div>
  )
}

/** How it moves from one question to the next. */
export function BehaviourEditor({ draft, onEdit }: PartProps) {
  const { appearance } = draft
  const edit = (change: Appearance) => onEdit({ appearance: { ...appearance, ...change } })
  const branches = draft.questions.some(({ branching }) => branching)
  return (
    <div className="flex flex-col gap-4">
      <Switch
        label="Shuffle the questions"
        hint={branches ? 'Not possible while a question leads somewhere else than to the next one.' : undefined}
        disabled={branches && appearance.shuffleQuestions !== true}
        checked={appearance.shuffleQuestions === true}
        onChange={(shuffleQuestions) => edit({ shuffleQuestions })}
      />
      <Switch
        label="People can go back to the question before"
        disabled={draft.questions.length < 2 && appearance.allowGoBack !== true}
        checked={appearance.allowGoBack === true}
        onChange={(allowGoBack) => edit({ allowGoBack })}
      />
      {appearance.allowGoBack === true && (
        <TextField
          label="Text of the button that goes back"
          placeholder="Back"
          value={textOf(appearance, 'backButtonText')}
          onValueChange={(backButtonText) => edit({ backButtonText })}
        />
      )}
      {draft.questions.some(({ optional }) => optional) && (
        <TextField
          label="Text of the button that skips an optional question"
          placeholder="Skip"
          value={textOf(appearance, 'skipButtonText')}
          onValueChange={(skipButtonText) => edit({ skipButtonText })}
        />
      )}
      {draft.type === 'popover' && (
        <CountField
          label="Wait before it opens, in seconds"
          hint="Counted from when all conditions fit. Empty opens it at once."
          value={typeof appearance.surveyPopupDelaySeconds === 'number' ? appearance.surveyPopupDelaySeconds : null}
          onChange={(surveyPopupDelaySeconds) => edit({ surveyPopupDelaySeconds })}
        />
      )}
    </div>
  )
}

/** Before the first question. */
export function IntroEditor({ draft, onEdit }: PartProps) {
  const { appearance } = draft
  const edit = (change: Appearance) => onEdit({ appearance: { ...appearance, ...change } })
  const text = (name: string) => textOf(appearance, name)
  return (
    <div className="flex flex-col gap-4">
      <Switch
        label="Begin with an intro"
        hint="Says what the survey is about. Without a title or text it is not shown."
        checked={appearance.displayIntroScreen === true}
        onChange={(displayIntroScreen) => edit({ displayIntroScreen })}
      />
      {appearance.displayIntroScreen === true && (
        <>
          <TextField label="Intro title" value={text('introScreenHeader')} onValueChange={(introScreenHeader) => edit({ introScreenHeader })} />
          <TextField
            label="Intro text"
            value={text('introScreenDescription')}
            onValueChange={(introScreenDescription) => edit({ introScreenDescription, introScreenDescriptionContentType: 'text' })}
          />
          <TextField label="Text of the button that begins" placeholder="Start" value={text('introScreenButtonText')} onValueChange={(introScreenButtonText) => edit({ introScreenButtonText })} />
        </>
      )}
    </div>
  )
}

/** After the last question. */
export function ThanksEditor({ draft, onEdit }: PartProps) {
  const { appearance } = draft
  const edit = (change: Appearance) => onEdit({ appearance: { ...appearance, ...change } })
  const text = (name: string) => textOf(appearance, name)
  return (
    <div className="flex flex-col gap-4">
      <Switch
        label="Thank people at the end"
        checked={appearance.displayThankYouMessage !== false}
        onChange={(displayThankYouMessage) => edit({ displayThankYouMessage })}
      />
      {appearance.displayThankYouMessage !== false && (
        <>
          <TextField label="Thank-you title" value={text('thankYouMessageHeader')} onValueChange={(thankYouMessageHeader) => edit({ thankYouMessageHeader })} />
          <TextField label="Thank-you text" value={text('thankYouMessageDescription')} onValueChange={(thankYouMessageDescription) => edit({ thankYouMessageDescription })} />
          <TextField
            label="Text of the button that closes it"
            placeholder="Close"
            value={text('thankYouMessageCloseButtonText')}
            onValueChange={(thankYouMessageCloseButtonText) => edit({ thankYouMessageCloseButtonText })}
          />
          {draft.type !== 'external_survey' && (
            <Switch
              label="Goes away by itself after 5 seconds"
              checked={appearance.autoDisappear === true}
              onChange={(autoDisappear) => edit({ autoDisappear })}
            />
          )}
        </>
      )}
    </div>
  )
}
