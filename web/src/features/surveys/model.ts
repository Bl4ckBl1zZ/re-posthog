/** Surveys in PostHog's format, as SDKs read them. */

import type { PropertyFilter } from '@/components/property-filter'

export type QuestionType = 'open' | 'link' | 'rating' | 'single_choice' | 'multiple_choice'
/** The place of a question, `end`, or `next_question`. */
export type Target = number | 'end' | 'next_question'

export type Branching =
  | { type: 'next_question' }
  | { type: 'end' }
  | { type: 'specific_question'; index: number }
  | { type: 'response_based'; responseValues: Record<string, Target> }

export interface QuestionTexts {
  question?: string
  description?: string | null
  buttonText?: string
  lowerBoundLabel?: string
  upperBoundLabel?: string
  choices?: string[]
  link?: string | null
}

export interface Question extends QuestionTexts {
  /** Answers are stored with it. A new question has none until it is saved. */
  id?: string
  type: QuestionType
  question: string
  descriptionContentType?: 'text' | 'html'
  optional?: boolean
  display?: 'number' | 'emoji'
  scale?: number
  isNpsQuestion?: boolean
  hasOpenChoice?: boolean
  shuffleOptions?: boolean
  skipSubmitButton?: boolean
  branching?: Branching | null
  /** Of open questions. */
  validation?: Rule[] | null
  translations?: Record<string, QuestionTexts>
}

export interface Rule {
  type: string
  value?: number
}

export type Appearance = Record<string, string | number | boolean | null | undefined>

export interface EventTrigger {
  name: string
  /** By name of the property. SDKs compare texts, and know one condition for each property. */
  propertyFilters?: Record<string, { values: string[]; operator: string }>
}

/** Operators of posthog-js for properties of events. */
export const TRIGGER_OPERATORS = [
  { value: 'exact', label: 'is' },
  { value: 'is_not', label: 'is not' },
  { value: 'icontains', label: 'contains' },
  { value: 'not_icontains', label: 'does not contain' },
  { value: 'regex', label: 'matches the pattern' },
  { value: 'not_regex', label: 'does not match the pattern' },
  { value: 'gt', label: 'is more than' },
  { value: 'lt', label: 'is less than' },
] as const

export interface ActionTrigger {
  id: number
  name?: string | null
}

export interface Conditions {
  url?: string
  urlMatchType?: string
  selector?: string
  seenSurveyWaitPeriodInDays?: number | null
  deviceTypes?: string[]
  deviceTypesMatchType?: string
  linkedFlagVariant?: string
  events?: { repeatedActivation?: boolean; values: EventTrigger[] } | null
  /** During the wait before the survey opens, one of these stops it. */
  cancelEvents?: { values: EventTrigger[] } | null
  actions?: { values: ActionTrigger[] } | null
}

export interface TargetGroup {
  properties?: PropertyFilter[]
  rollout_percentage?: number | null
}

export interface TargetFilters {
  groups: TargetGroup[]
}

export type SurveyType = 'popover' | 'widget' | 'api' | 'external_survey'
/** Where people meet a survey. */
export const TYPES: Record<SurveyType, string> = {
  popover: 'Popover',
  widget: 'Feedback button',
  external_survey: 'Hosted page',
  api: 'API',
}
export type PaceUnit = 'day' | 'week' | 'month'
export type Schedule = 'once' | 'recurring' | 'always'

export interface FlagOfSurvey {
  id: number
  key: string
  filters: TargetFilters & { multivariate?: { variants?: { key: string }[] } | null }
}

export interface Survey {
  id: string
  name: string
  description: string
  type: SurveyType
  questions: Question[] | null
  conditions: Conditions | null
  appearance: Appearance | null
  translations: Record<string, Record<string, string>> | null
  base_language: string
  linked_flag: FlagOfSurvey | null
  linked_flag_id: number | null
  targeting_flag: FlagOfSurvey | null
  schedule: Schedule | null
  iteration_count: number | null
  iteration_frequency_days: number | null
  repeat_until_stopped: boolean
  current_iteration: number | null
  enable_partial_responses: boolean | null
  responses_limit: number | null
  /** So many responses in each interval, an even share a day. */
  response_sampling_limit: number | null
  response_sampling_interval: number | null
  response_sampling_interval_type: PaceUnit | null
  enable_iframe_embedding: boolean
  start_date: string | null
  end_date: string | null
  archived: boolean
  created_at: string
  created_by: { first_name: string; email: string } | null
}

/** What the editor changes. */
export interface Draft {
  name: string
  description: string
  type: SurveyType
  questions: Question[]
  conditions: Conditions
  appearance: Appearance
  translations: Record<string, Record<string, string>>
  base_language: string
  linked_flag_id: number | null
  /** Null shows it to everybody. */
  targeting: TargetFilters | null
  schedule: Schedule
  iteration_count: number | null
  iteration_frequency_days: number | null
  repeat_until_stopped: boolean
  enable_partial_responses: boolean
  responses_limit: number | null
  /** So many responses in each interval, an even share a day. */
  response_sampling_limit: number | null
  response_sampling_interval: number | null
  response_sampling_interval_type: PaceUnit | null
  enable_iframe_embedding: boolean
}

export const toDraft = (survey: Survey): Draft => ({
  name: survey.name,
  description: survey.description,
  type: survey.type,
  questions: survey.questions ?? [],
  conditions: survey.conditions ?? {},
  appearance: survey.appearance ?? {},
  translations: survey.translations ?? {},
  base_language: survey.base_language,
  linked_flag_id: survey.linked_flag_id,
  targeting: survey.targeting_flag?.filters ?? null,
  schedule: survey.schedule ?? 'once',
  iteration_count: survey.iteration_count,
  iteration_frequency_days: survey.iteration_frequency_days,
  repeat_until_stopped: survey.repeat_until_stopped,
  enable_partial_responses: survey.enable_partial_responses ?? false,
  responses_limit: survey.responses_limit,
  response_sampling_limit: survey.response_sampling_limit,
  response_sampling_interval: survey.response_sampling_interval,
  response_sampling_interval_type: survey.response_sampling_interval_type,
  enable_iframe_embedding: survey.enable_iframe_embedding,
})

/** The body of a request that saves these edits. */
export function toBody({ targeting, ...rest }: Partial<Draft>): Record<string, unknown> {
  if (targeting === undefined) return rest
  return targeting === null
    ? { ...rest, remove_targeting_flag: true }
    : { ...rest, targeting_flag_filters: { groups: targeting.groups } }
}

/** The page of an `external_survey`, for anybody with the link. */
export const publicUrl = (id: string) => `${window.location.origin}/external_surveys/${id}`

export type Status = 'draft' | 'running' | 'complete'

export const statusOf = (survey: Pick<Survey, 'start_date' | 'end_date'>): Status =>
  survey.end_date !== null ? 'complete' : survey.start_date !== null ? 'running' : 'draft'

// --- Questions -----------------------------------------------------------------------

export const QUESTION_TYPES: { value: QuestionType; label: string }[] = [
  { value: 'open', label: 'Freeform text' },
  { value: 'rating', label: 'Rating' },
  { value: 'single_choice', label: 'Single choice' },
  { value: 'multiple_choice', label: 'Multiple choice' },
  { value: 'link', label: 'Link or notification' },
]

export const isChoice = ({ type }: Question) => type === 'single_choice' || type === 'multiple_choice'

export function newQuestion(type: QuestionType, before?: Question): Question {
  const { id, optional, description, descriptionContentType, buttonText } = before ?? {}
  const question: Question = {
    type,
    question: before?.question ?? '',
    ...(id !== undefined && { id }),
    ...(optional !== undefined && { optional }),
    ...(description !== undefined && { description }),
    ...(descriptionContentType !== undefined && { descriptionContentType }),
    ...(buttonText !== undefined && { buttonText }),
  }
  if (type === 'rating') {
    return { ...question, display: 'number', scale: 5, lowerBoundLabel: 'Unlikely', upperBoundLabel: 'Very likely' }
  }
  if (type === 'single_choice' || type === 'multiple_choice') {
    return { ...question, choices: before?.choices ?? ['Yes', 'No'] }
  }
  return type === 'link' ? { ...question, link: '' } : question
}

/** Points the branches of all questions to where their targets are now. A target that is gone becomes the next one. */
function withPlaces(questions: Question[], placeOf: (index: number) => number | undefined): Question[] {
  return questions.map((question) => {
    const { branching } = question
    if (branching?.type === 'specific_question') {
      const index = placeOf(branching.index)
      return { ...question, branching: index === undefined ? null : { ...branching, index } }
    }
    if (branching?.type === 'response_based') {
      const targets = Object.entries(branching.responseValues).map(([answer, target]): [string, Target] => [
        answer,
        typeof target === 'number' ? (placeOf(target) ?? 'next_question') : target,
      ])
      return { ...question, branching: { ...branching, responseValues: Object.fromEntries(targets) } }
    }
    return question
  })
}

export function moveQuestion(questions: readonly Question[], from: number, to: number): Question[] {
  if (to < 0 || to >= questions.length) return [...questions]
  const order = questions.map((_, index) => index)
  order.splice(to, 0, ...order.splice(from, 1))
  return withPlaces(
    order.map((index) => questions[index]!),
    (index) => order.indexOf(index),
  )
}

export function removeQuestion(questions: readonly Question[], removed: number): Question[] {
  return withPlaces(questions.toSpliced(removed, 1), (index) =>
    index === removed ? undefined : index > removed ? index - 1 : index,
  )
}

const BUCKETS: Record<number, [string, string][]> = {
  2: [['positive', 'Thumbs up'], ['negative', 'Thumbs down']],
  3: [['negative', '1'], ['neutral', '2'], ['positive', '3']],
  5: [['negative', '1 to 2'], ['neutral', '3'], ['positive', '4 to 5']],
  7: [['negative', '1 to 3'], ['neutral', '4'], ['positive', '5 to 7']],
  10: [['detractors', '0 to 6'], ['passives', '7 to 8'], ['promoters', '9 to 10']],
}

/** What a question can branch by: keys of `responseValues` with their names. */
export function answersOf(question: Question): [string, string][] {
  if (question.type === 'rating') return BUCKETS[question.scale ?? 5] ?? []
  if (question.type !== 'single_choice') return []
  return (question.choices ?? []).map((choice, index) => [String(index), choice || `Choice ${index + 1}`])
}

export function ratingsOf(question: Question): number[] {
  const scale = question.scale ?? 5
  return scale === 10 ? Array.from({ length: 11 }, (_, index) => index) : Array.from({ length: scale }, (_, index) => index + 1)
}

export type Response = number | string | string[] | null

/** Where the survey goes after an answer, by the rules of posthog-js. */
export function nextStep(questions: readonly Question[], index: number, response: Response): number | 'end' {
  const question = questions[index]
  const next = index + 1 < questions.length ? index + 1 : 'end'
  const branching = question?.branching
  if (!question || !branching || branching.type === 'next_question') return next
  if (branching.type === 'end') return 'end'
  if (branching.type === 'specific_question') return branching.index
  let answer: string | undefined
  if (question.type === 'rating' && typeof response === 'number') {
    const buckets = answersOf(question)
    const place = buckets.findIndex(([, range]) => {
      const [from = 0, to = from] = range.split(' to ').map(Number)
      return response >= from && response <= to
    })
    // Thumbs up is 1, and thumbs down is 2.
    answer = buckets[question.scale === 2 ? response - 1 : place]?.[0]
  } else if (question.type === 'single_choice' && response !== null) {
    const choices = question.choices ?? []
    const place = choices.indexOf(String(response))
    answer = String(place === -1 && question.hasOpenChoice ? choices.length - 1 : place)
  }
  const target = answer === undefined ? undefined : branching.responseValues[answer]
  return target === undefined || target === 'next_question' ? next : target
}

// --- Languages -----------------------------------------------------------------------

export const isLanguage = (code: string) => /^[a-z]{2,3}(-[a-z0-9]{2,8}){0,3}$/.test(code)
export const toLanguage = (code: string) => code.trim().toLowerCase().replaceAll('_', '-')

export function languageName(code: string): string {
  try {
    return new Intl.DisplayNames('en', { type: 'language' }).of(code) ?? code
  } catch {
    return code
  }
}

/** Every language with a translation, in the survey or in one of its questions. */
export function languagesOf({ translations, questions }: Pick<Draft, 'translations' | 'questions'>): string[] {
  const codes = [translations, ...questions.map((question) => question.translations ?? {})].flatMap((all) => Object.keys(all))
  return [...new Set(codes)].sort()
}

const given = (texts: object | undefined) =>
  Object.fromEntries(
    Object.entries(texts ?? {}).filter(([, text]) =>
      Array.isArray(text) ? text.every((choice) => choice !== '') : text !== '' && text !== null,
    ),
  )

/** The question as someone with this language sees it. */
export function translated(question: Question, language: string | null): Question {
  return language === null ? question : { ...question, ...given(question.translations?.[language]) }
}

export function translatedTexts(draft: Pick<Draft, 'appearance' | 'translations'>, language: string | null): Appearance {
  return language === null ? draft.appearance : { ...draft.appearance, ...given(draft.translations[language]) }
}

/** Leaves out translations that nobody has filled in. The server takes a list of choices only as a whole. */
export function withoutEmpty(draft: Partial<Draft>): Partial<Draft> {
  const clean = <T extends object>(all: Record<string, T>) =>
    Object.fromEntries(
      Object.entries(all).flatMap(([code, texts]) => {
        const filled = given(texts) as T
        return Object.keys(filled).length > 0 ? [[code, filled]] : []
      }),
    )
  return {
    ...draft,
    ...(draft.translations && { translations: clean(draft.translations) }),
    ...(draft.questions && {
      questions: draft.questions.map((question) =>
        question.translations ? { ...question, translations: clean(question.translations) } : question,
      ),
    }),
  }
}

/** Adds each line of a pasted text as a choice. Marks of lists in front of it go away, as do empty lines and choices that are there. */
export function readChoices(text: string, before: readonly string[] = []): string[] {
  const lines = text
    .split(/\r?\n|\t/)
    .map((line) => line.replace(/^\s*(?:[-*•‣–]|\d{1,3}[.)])\s+/, '').trim())
    .filter((line) => line !== '')
  return [...new Set(lines)].filter((line) => !before.includes(line))
}

/** With one more empty choice. An own answer stays the last one, and its branch and translations move with it. */
export function withNewChoice(question: Question): Question {
  const { choices = [], hasOpenChoice, translations, branching } = question
  const place = hasOpenChoice ? Math.max(0, choices.length - 1) : choices.length
  const longer = (all: string[]) => all.toSpliced(place, 0, '')
  return {
    ...question,
    choices: longer(choices),
    ...(translations && {
      translations: Object.fromEntries(
        Object.entries(translations).map(([code, texts]) => [code, texts.choices ? { ...texts, choices: longer(texts.choices) } : texts]),
      ),
    }),
    ...(branching?.type === 'response_based' && {
      branching: {
        ...branching,
        responseValues: Object.fromEntries(
          Object.entries(branching.responseValues).map(([key, target]): [string, Target] => [
            String(Number(key) >= place ? Number(key) + 1 : Number(key)),
            target,
          ]),
        ),
      },
    }),
  }
}

/** The longest and shortest answer that an open question takes. */
export const lengthOf = ({ validation }: Question, type: 'min_length' | 'max_length') =>
  validation?.find((rule) => rule.type === type)?.value ?? null

export function withLength(question: Question, type: 'min_length' | 'max_length', value: number | null): Question {
  const others = (question.validation ?? []).filter((rule) => rule.type !== type)
  return { ...question, validation: value === null ? others : [...others, { type, value }] }
}

/** Whether an answer can be sent by the click that chooses it. */
export const canSkipSubmit = (question: Question) =>
  question.type === 'rating' || (question.type === 'single_choice' && question.hasOpenChoice !== true)

/** An intro without any text is not shown, as in the SDKs. */
export const hasIntro = ({ displayIntroScreen, introScreenHeader, introScreenDescription }: Appearance) =>
  displayIntroScreen === true && Boolean(introScreenHeader || introScreenDescription)

// --- Looks ---------------------------------------------------------------------------

/** The look of posthog-js without any settings. */
export const DEFAULT_LOOK = {
  backgroundColor: '#eeeded',
  borderColor: '#c9c6c6',
  submitButtonColor: '#000000',
  submitButtonTextColor: '#ffffff',
  ratingButtonColor: '#ffffff',
  ratingButtonActiveColor: '#000000',
} as const

export interface Theme {
  id: string
  name: string
  look: Appearance
}

const theme = (
  name: string,
  [background, text, border, button, buttonText, rating, active, input]: [string, string, string, string, string, string, string, string],
): Theme => ({
  id: name.toLowerCase(),
  name,
  look: {
    backgroundColor: background,
    textColor: text,
    borderColor: border,
    submitButtonColor: button,
    submitButtonTextColor: buttonText,
    ratingButtonColor: rating,
    ratingButtonActiveColor: active,
    inputBackground: input,
    inputTextColor: text,
  },
})

/** Ready sets of colours. Each part can still be changed. */
export const THEMES: readonly Theme[] = [
  { id: 'classic', name: 'Classic', look: { ...DEFAULT_LOOK, textColor: '', inputBackground: '#ffffff', inputTextColor: '' } },
  theme('Paper', ['#ffffff', '#1a1a1a', '#dcdcdc', '#1a1a1a', '#ffffff', '#f2f2f2', '#1a1a1a', '#ffffff']),
  theme('Lagoon', ['#eef7fa', '#123b4a', '#a9d3df', '#0f7490', '#ffffff', '#d5ebf1', '#0f7490', '#ffffff']),
  theme('Dusk', ['#fff4ec', '#57291a', '#f1c3a5', '#c2410c', '#ffffff', '#fde2d0', '#c2410c', '#ffffff']),
  theme('Moss', ['#f1f7ee', '#25391f', '#b9d3ad', '#3f6b2f', '#ffffff', '#dcebd5', '#3f6b2f', '#ffffff']),
  theme('Graphite', ['#26282c', '#f3f4f6', '#454950', '#f3f4f6', '#26282c', '#3a3d43', '#f3f4f6', '#33363b']),
  theme('Night', ['#10172b', '#e4eafc', '#2b3860', '#6d8bff', '#0b1020', '#1d2847', '#6d8bff', '#18213c']),
]

/** The theme with all of these colours, if there is one. */
export const themeOf = (appearance: Appearance) =>
  THEMES.find(({ look }) => Object.entries(look).every(([name, value]) => (appearance[name] ?? '') === value))
