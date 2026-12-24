import {
  Bug,
  CalendarClock,
  ClipboardPen,
  DoorOpen,
  FlaskConical,
  Gauge,
  Heart,
  Lightbulb,
  type LucideIcon,
  Megaphone,
  MessageSquareText,
  Microscope,
  Rocket,
  Signpost,
  Smile,
  SquarePen,
  Telescope,
} from 'lucide-react'

import { type Appearance, type Conditions, DEFAULT_LOOK, type Draft, type Question } from './model'

/** What a new survey looks like if the project has no look of its own. */
export const USUAL_LOOK: Appearance = {
  ...DEFAULT_LOOK,
  position: 'right',
  submitButtonText: 'Submit',
  placeholder: 'Start typing...',
  displayThankYouMessage: true,
  thankYouMessageHeader: 'Thank you for your feedback!',
}

const EMPTY: Draft = {
  name: '',
  description: '',
  type: 'popover',
  questions: [{ type: 'open', question: 'What is on your mind?' }],
  conditions: {},
  appearance: {},
  translations: {},
  base_language: 'en',
  linked_flag_id: null,
  targeting: null,
  schedule: 'once',
  iteration_count: null,
  iteration_frequency_days: null,
  repeat_until_stopped: false,
  enable_partial_responses: true,
  responses_limit: null,
  response_sampling_limit: null,
  response_sampling_interval: null,
  response_sampling_interval_type: null,
  enable_iframe_embedding: false,
}

export interface Template {
  id: string
  title: string
  description: string
  icon: LucideIcon
  /** Beside the title. */
  badge?: string
  /** Large, at the top. */
  featured?: boolean
  questions: Question[]
  type?: Draft['type']
  /** On top of the look of the project. */
  appearance?: Appearance
  conditions?: Conditions
}

const open = (question: string, more: Partial<Question> = {}): Question => ({ type: 'open', question, ...more })
const score = (question: string, scale: number, lowerBoundLabel: string, upperBoundLabel: string, more: Partial<Question> = {}): Question => ({
  type: 'rating',
  question,
  display: 'number',
  scale,
  lowerBoundLabel,
  upperBoundLabel,
  skipSubmitButton: true,
  ...more,
})
const one = (question: string, choices: string[], more: Partial<Question> = {}): Question => ({
  type: 'single_choice',
  question,
  choices,
  // Whoever writes an own answer needs the button.
  skipSubmitButton: more.hasOpenChoice !== true,
  ...more,
})
const several = (question: string, choices: string[], more: Partial<Question> = {}): Question => ({ type: 'multiple_choice', question, choices, ...more })

export const TEMPLATES: readonly Template[] = [
  {
    id: 'feedback',
    title: 'Open feedback',
    description: 'One open question, for whatever people want to tell you.',
    icon: MessageSquareText,
    badge: 'Used most',
    featured: true,
    questions: [open('Is there anything that we could do better?')],
  },
  {
    id: 'announcement',
    title: 'Announcement',
    description: 'Shows news with a button that leads somewhere.',
    icon: Megaphone,
    badge: 'No question',
    featured: true,
    questions: [
      { type: 'link', question: 'Something new is here', description: 'Say in one sentence what people can do now.', buttonText: 'Have a look', link: '' },
    ],
    appearance: { displayThankYouMessage: false },
  },
  {
    id: 'nps',
    title: 'Net promoter score',
    description: 'How likely people are to recommend you, from 0 to 10.',
    icon: Gauge,
    featured: true,
    questions: [
      score('Would you recommend us to somebody you know?', 10, 'Surely not', 'Surely', { isNpsQuestion: true }),
      open('What is the main reason for that number?', { optional: true }),
    ],
  },
  {
    id: 'pmf',
    title: 'Product-market fit',
    description: 'How much people would miss your product.',
    icon: Heart,
    featured: true,
    questions: [
      one('How often do you use the product?', ['Daily', 'Every week', 'Every month', 'Less often']),
      one('If it were gone tomorrow, how would you feel?', ['I would not mind', 'A little disappointed', 'Very disappointed']),
    ],
  },
  {
    id: 'csat',
    title: 'Customer satisfaction',
    description: 'How satisfied people are with something they just did.',
    icon: Smile,
    questions: [
      score('How satisfied are you with it?', 5, 'Not at all', 'Completely', { display: 'emoji' }),
      open('What could be better?', { optional: true }),
    ],
  },
  {
    id: 'interview',
    title: 'User interview',
    description: 'Invites people to book a call with you.',
    icon: CalendarClock,
    questions: [
      {
        type: 'link',
        question: 'Do you have 30 minutes to talk with us?',
        description: 'We want to understand how you work, and what gets in your way.',
        buttonText: 'Choose a time',
        link: '',
      },
    ],
    appearance: { thankYouMessageHeader: 'Great, see you soon!' },
  },
  {
    id: 'ces',
    title: 'Customer effort score',
    description: 'How easy it was to get something done.',
    icon: Signpost,
    questions: [score('It was easy to get done what I came for.', 7, 'I disagree', 'I agree')],
  },
  {
    id: 'cancellation',
    title: 'Cancellation',
    description: 'Why people end their subscription.',
    icon: DoorOpen,
    questions: [
      several('What made you decide to leave?', ['I do not need it any more', 'I use something else now', 'It was too hard to use', 'It costs too much', 'Something else'], {
        hasOpenChoice: true,
      }),
      open('What would have made you stay?', { optional: true }),
    ],
  },
  {
    id: 'attribution',
    title: 'How people found you',
    description: 'Which ways lead people to your product.',
    icon: Telescope,
    questions: [
      one('How did you find us?', ['A search engine', 'An AI assistant', 'Social media', 'Somebody told me', 'Something else'], { hasOpenChoice: true }),
      open('What were you looking for when you came here?', { optional: true }),
    ],
  },
  {
    id: 'exception',
    title: 'After an error',
    description: 'Asks what people were doing when something broke.',
    icon: Bug,
    questions: [open('Something just went wrong', { description: 'We know what broke. What did you want to do when it happened?' })],
    conditions: { seenSurveyWaitPeriodInDays: 14, events: { repeatedActivation: true, values: [{ name: '$exception' }] } },
    appearance: { surveyPopupDelaySeconds: 2 },
  },
  {
    id: 'request',
    title: 'Feature request',
    description: 'Lets people choose what you should build next.',
    icon: Lightbulb,
    questions: [
      one('What should we work on next?', ['Reports and charts', 'An app for phones', 'More of the API', 'More integrations', 'Something else'], { hasOpenChoice: true }),
      open('What could you do with it that you cannot do today?', { optional: true }),
    ],
  },
  {
    id: 'onboarding',
    title: 'Onboarding',
    description: 'First impressions, while people still remember them.',
    icon: Rocket,
    questions: [
      score('How was getting started?', 5, 'Hard', 'Easy', { display: 'emoji' }),
      open('Where did you get stuck?', { optional: true }),
    ],
    conditions: { seenSurveyWaitPeriodInDays: 1 },
  },
  {
    id: 'beta',
    title: 'Beta feedback',
    description: 'What people think of something new before all have it.',
    icon: FlaskConical,
    questions: [
      score('How do you like this new feature?', 5, 'Not yet', 'A lot'),
      several('What still needs work?', ['Speed', 'The look', 'What it can do', 'The documentation', 'Nothing']),
      open('Anything else that we should know?', { optional: true }),
    ],
  },
  {
    id: 'intake',
    title: 'Research sign-up',
    description: 'A page with a link, to find people for your research.',
    icon: ClipboardPen,
    badge: 'Hosted',
    type: 'external_survey',
    questions: [
      one('May we talk with you for half an hour?', ['Yes', 'Maybe later', 'No'], { description: 'We want to learn how people use the product.' }),
      open('Which email address can we write to?', { description: 'We send you an invitation.' }),
      open('What would you like to talk about?', { optional: true, buttonText: 'Send' }),
    ],
    appearance: { allowGoBack: true, thankYouMessageHeader: 'Thank you! You will hear from us.' },
  },
  {
    id: 'research',
    title: 'Product research',
    description: 'A longer page with a link: who people are, and what they need.',
    icon: Microscope,
    badge: 'Hosted',
    type: 'external_survey',
    questions: [
      one('What do you do?', ['I lead a company or team', 'Product', 'Engineering', 'Design', 'Marketing', 'Something else'], { hasOpenChoice: true }),
      one('How often do you use the product?', ['Daily', 'Every week', 'Every month', 'Hardly ever']),
      score('Would you recommend it to a colleague?', 10, 'Surely not', 'Surely', { isNpsQuestion: true }),
      open('What does it do best for you?'),
      open('What should change first?'),
      open('What would you use if it did not exist?', { optional: true, buttonText: 'Send' }),
    ],
    appearance: { allowGoBack: true, thankYouMessageHeader: 'Thank you for your time!' },
  },
]

export const BLANK: Template = {
  id: 'blank',
  title: 'Blank survey',
  description: 'Start with one open question.',
  icon: SquarePen,
  questions: EMPTY.questions,
}

/** `look` is that of new surveys of the project. */
export function draftOf(template: Template, look: Appearance = {}): Draft {
  const { id, title, type = 'popover', questions, appearance, conditions = {} } = template
  return {
    ...EMPTY,
    name: id === 'blank' ? '' : title,
    type,
    questions,
    conditions,
    appearance: { ...USUAL_LOOK, ...look, ...appearance },
  }
}

/** A free name: the server takes each only once. */
export function freeName(name: string, taken: readonly string[]): string {
  if (name === '' || !taken.includes(name)) return name
  for (let number = 2; ; number++) if (!taken.includes(`${name} ${number}`)) return `${name} ${number}`
}
