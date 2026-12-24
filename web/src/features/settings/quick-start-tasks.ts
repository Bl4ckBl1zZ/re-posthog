import { ChartArea, Flag, FlaskConical, Globe, type LucideIcon, MessageSquareText, Play, ScrollText, TriangleAlert } from 'lucide-react'

import type { ProjectPath } from '@/app/nav'

import type { EnvironmentSettings } from './api'

export type ProductKey = 'product_analytics' | 'web_analytics' | 'session_replay' | 'feature_flags' | 'experiments' | 'surveys' | 'error_tracking' | 'logs'

export interface Task {
  id: string
  title: string
  description: string
  to: ProjectPath
  hash?: string
  /** What the project shows by itself. Other tasks are done once somebody has opened them. */
  isDone?: (environment: EnvironmentSettings) => boolean
}

export interface Product {
  key: ProductKey
  name: string
  description: string
  icon: LucideIcon
  tasks: Task[]
}

/** First in every list. */
export const FIRST_EVENT: Task = {
  id: 'ingest_first_event',
  title: 'Send your first event',
  description: 'Install an SDK in your app, or send one with a script.',
  to: '/project/$teamId/settings/install',
  hash: 'snippet',
  isDone: ({ ingested_event }) => ingested_event,
}

const isOn = (name: string) => (environment: EnvironmentSettings) => environment.settings[name] === true

export const PRODUCTS: Product[] = [
  {
    key: 'product_analytics',
    name: 'Product analytics',
    description: 'See what people do, where they stop and who comes back',
    icon: ChartArea,
    tasks: [
      { id: 'create_first_insight', title: 'Create your first insight', description: 'A trend, a funnel, retention or paths.', to: '/project/$teamId/insights/new' },
      { id: 'create_first_dashboard', title: 'Create your first dashboard', description: 'Several insights beside each other.', to: '/project/$teamId/dashboard' },
      { id: 'define_actions', title: 'Define actions', description: 'Put events that belong together under one name.', to: '/project/$teamId/actions' },
      { id: 'create_cohort', title: 'Create a cohort', description: 'A group of people, by what they did or are.', to: '/project/$teamId/cohorts/new' },
    ],
  },
  {
    key: 'web_analytics',
    name: 'Web analytics',
    description: 'Visitors, sources and pages of your website',
    icon: Globe,
    tasks: [
      {
        id: 'add_authorized_domain',
        title: 'Add your domain',
        description: 'The addresses that belong to your app.',
        to: '/project/$teamId/settings/web-analytics',
        hash: 'web-analytics-authorized-urls',
        isDone: ({ app_urls }) => app_urls.length > 0,
      },
      {
        id: 'set_up_web_vitals',
        title: 'Turn on web vitals',
        description: 'How fast pages show up and react.',
        to: '/project/$teamId/settings/web-analytics',
        hash: 'web-vitals-autocapture',
        isDone: isOn('autocapture_web_vitals_opt_in'),
      },
      { id: 'review_web_analytics_dashboard', title: 'Look at your visitors', description: 'Views, sessions and where people come from.', to: '/project/$teamId/web' },
    ],
  },
  {
    key: 'session_replay',
    name: 'Session replay',
    description: 'Watch how people use your app',
    icon: Play,
    tasks: [
      {
        id: 'setup_session_recordings',
        title: 'Record sessions',
        description: 'Turn recording on for this project.',
        to: '/project/$teamId/settings/recordings',
        isDone: ({ session_recording_opt_in }) => session_recording_opt_in,
      },
      { id: 'watch_session_recording', title: 'Watch your first recording', description: 'See what somebody really did.', to: '/project/$teamId/replay' },
    ],
  },
  {
    key: 'feature_flags',
    name: 'Feature flags',
    description: 'Switch features on for some people, without a release',
    icon: Flag,
    tasks: [
      { id: 'create_feature_flag', title: 'Create your first flag', description: 'For some people, a share of them, or all.', to: '/project/$teamId/feature_flags' },
      { id: 'evaluate_flags_on_server', title: 'Make a key for your servers', description: 'So that they decide themselves, without asking each time.', to: '/project/$teamId/settings/server-keys' },
    ],
  },
  {
    key: 'experiments',
    name: 'Experiments',
    description: 'Test which of two versions works better',
    icon: FlaskConical,
    tasks: [{ id: 'create_experiment', title: 'Create your first experiment', description: 'Two versions and a goal to compare them by.', to: '/project/$teamId/experiments/new' }],
  },
  {
    key: 'surveys',
    name: 'Surveys',
    description: 'Ask people in your app',
    icon: MessageSquareText,
    tasks: [
      { id: 'enable_surveys', title: 'Turn surveys on', description: 'The web SDK shows them only then.', to: '/project/$teamId/settings/surveys', isDone: isOn('surveys_opt_in') },
      { id: 'create_survey', title: 'Create your first survey', description: 'From a template or from nothing.', to: '/project/$teamId/surveys/new' },
    ],
  },
  {
    key: 'error_tracking',
    name: 'Error tracking',
    description: 'Find the errors of your app and who had them',
    icon: TriangleAlert,
    tasks: [
      {
        id: 'enable_error_tracking',
        title: 'Record errors',
        description: 'Those that your code does not catch.',
        to: '/project/$teamId/settings/error-tracking',
        isDone: isOn('autocapture_exceptions_opt_in'),
      },
      { id: 'upload_source_maps', title: 'Upload source maps', description: 'They make traces of minified code readable.', to: '/project/$teamId/error_tracking/source-maps' },
      { id: 'view_first_error', title: 'Look at your errors', description: 'Sorted by how many people had them.', to: '/project/$teamId/error_tracking' },
    ],
  },
  {
    key: 'logs',
    name: 'Logs',
    description: 'Search the logs of your servers',
    icon: ScrollText,
    tasks: [{ id: 'view_first_logs', title: 'Look at your logs', description: 'The page has the address to send them to.', to: '/project/$teamId/logs' }],
  },
]

export type TaskState = 'completed' | 'skipped'

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value)

/** What was opened or skipped, in PostHog's names. It is the same for everybody in the project. */
export function savedTasks({ settings }: Pick<EnvironmentSettings, 'settings'>): Record<string, TaskState> {
  const stored = settings.onboarding_tasks
  if (!isObject(stored)) return {}
  return Object.fromEntries(Object.entries(stored).filter((task): task is [string, TaskState] => task[1] === 'completed' || task[1] === 'skipped'))
}

export const stateOf = (task: Task, environment: EnvironmentSettings): TaskState | undefined =>
  task.isDone?.(environment) ? 'completed' : savedTasks(environment)[task.id]

/** The products that somebody has chosen for this project. Without a choice the first one. */
export function chosenProducts({ settings }: Pick<EnvironmentSettings, 'settings'>): ProductKey[] {
  const stored: readonly unknown[] = Array.isArray(settings.onboarding_products) ? settings.onboarding_products : []
  // In the order of the choice: the first one is where to start.
  const chosen = stored.flatMap((name) => PRODUCTS.find(({ key }) => key === name)?.key ?? [])
  return chosen.length > 0 ? chosen : ['product_analytics']
}

/** The first event, and then the tasks of the product. */
export const tasksOf = (key: ProductKey): Task[] => [FIRST_EVENT, ...(PRODUCTS.find((product) => product.key === key)?.tasks ?? [])]
