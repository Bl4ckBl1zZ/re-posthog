export interface Missing {
  name: string
  /** What people did there. */
  what: string
  /** The way to get as close as possible, or `null` if there is none. */
  instead: string | null
  /** Pages for it, below `/project/<id>/`. */
  links?: readonly { label: string; to: string }[]
  /** Old addresses. Anything below them leads here too. */
  addresses: readonly string[]
}

const SQL = { label: 'SQL', to: 'sql' }
const DESTINATIONS = { label: 'Destinations', to: 'destinations' }
const AI = { label: 'AI observability', to: 'ai' }

/** Products of PostHog that are not part of this app. */
export const MISSING: Readonly<Record<string, Missing>> = {
  heatmaps: {
    name: 'Heatmaps',
    what: 'Where people click on a page, and how far they scroll.',
    instead: 'Session replay shows what single people did on a page. Clicks per element can be counted with SQL.',
    links: [{ label: 'Session replay', to: 'replay' }, SQL],
    addresses: ['heatmaps'],
  },
  toolbar: {
    name: 'Toolbar',
    what: 'Clicking on elements of your own site to make actions of them.',
    instead: 'Make an action and write the selector of the element by hand.',
    links: [{ label: 'Actions', to: 'actions' }],
    addresses: ['toolbar'],
  },
  notebooks: {
    name: 'Notebooks',
    what: 'Texts with charts and recordings between them.',
    instead: 'A dashboard can have tiles of text between its charts.',
    links: [{ label: 'Dashboards', to: 'dashboard' }],
    addresses: ['notebooks'],
  },
  workflows: {
    name: 'Workflows',
    what: 'Steps with waits, conditions and messages after an event.',
    instead: 'A destination sends one message for each event that fits its filters.',
    links: [DESTINATIONS],
    addresses: ['workflows', 'messaging', 'campaigns'],
  },
  broadcasts: {
    name: 'Broadcasts',
    what: 'One message to a group of people.',
    instead: 'Export the persons of a cohort, and send the message with your mail service.',
    links: [{ label: 'Cohorts', to: 'cohorts' }],
    addresses: ['broadcasts'],
  },
  transactional: {
    name: 'Transactional messages',
    what: 'Templates for messages that your app sends.',
    instead: 'An email destination has its own text, and sends it for an event.',
    links: [DESTINATIONS],
    addresses: ['transactional'],
  },
  assistant: {
    name: 'PostHog AI',
    what: 'Asking questions about your data in words.',
    instead: 'Connect an assistant of your own. It can read your data and make insights through MCP.',
    links: [{ label: 'Connect an assistant', to: 'ai/mcp' }],
    addresses: ['max'],
  },
  sources: {
    name: 'Data warehouse sources',
    what: 'Tables from Stripe, Postgres and other services next to your events.',
    instead: 'SQL works on events, persons, groups and sessions. Send what you need from elsewhere as events.',
    links: [SQL],
    addresses: ['data-management/sources', 'data-warehouse', 'pipeline/new/source', 'pipeline/sources', 'data-pipelines/sources'],
  },
  transformations: {
    name: 'Transformations',
    what: 'Changing events when they arrive.',
    instead: 'Change the event before you send it. The option `before_send` of the SDKs does that in one place.',
    addresses: ['data-management/transformations', 'pipeline/transformations', 'pipeline/new/transformation', 'data-pipelines/transformations'],
  },
  'event-filtering': {
    name: 'Event ingestion filtering',
    what: 'Dropping events when they arrive.',
    instead: 'Do not send them: the option `before_send` of the SDKs can drop an event.',
    links: [{ label: 'Filters in the settings', to: 'settings/filters' }],
    addresses: ['data-management/event-filtering'],
  },
  'web-scripts': {
    name: 'Web scripts',
    what: 'Running a script or a banner on your site.',
    instead: 'Put the script into your site. A feature flag can turn it on and off.',
    links: [{ label: 'Feature flags', to: 'feature_flags' }],
    addresses: ['web-scripts', 'pipeline/site-apps', 'pipeline/new/site-app', 'data-pipelines/site-apps'],
  },
  migrations: {
    name: 'Managed migrations',
    what: 'Taking over old events from another service.',
    instead: 'Send old events with their own `timestamp` to `/batch/`, with `historical_migration` set to true.',
    addresses: ['managed_migrations', 'managed-migrations'],
  },
  endpoints: {
    name: 'Endpoints',
    what: 'A query with an address of its own.',
    instead: 'Send the query to the query API with a personal API key. It takes SQL.',
    links: [{ label: 'API keys', to: 'settings/api-keys' }, SQL],
    addresses: ['endpoints', 'embedded-analytics'],
  },
  metrics: {
    name: 'Metrics',
    what: 'Charts of OpenTelemetry metrics.',
    instead: 'Logs and traces of OpenTelemetry work here, metrics do not.',
    links: [{ label: 'Logs', to: 'logs' }],
    addresses: ['metrics'],
  },
  'data-catalog': {
    name: 'Data catalog',
    what: 'Looking up tables and measures.',
    instead: 'The SQL page has a list of all tables with their columns.',
    links: [SQL],
    addresses: ['data-catalog'],
  },
  'business-intelligence': {
    name: 'Business intelligence',
    what: 'Reports and worksheets from tables.',
    instead: 'Write SQL, and save it as an insight for a dashboard.',
    links: [SQL, { label: 'Dashboards', to: 'dashboard' }],
    addresses: ['business-intelligence', 'worksheets'],
  },
  variables: {
    name: 'SQL variables',
    what: 'All variables of queries in one list.',
    instead: 'Variables are made and changed on the SQL page, next to the query.',
    links: [SQL],
    addresses: ['data-management/variables', 'settings/variables'],
  },
  support: {
    name: 'Support',
    what: 'Answering tickets of your users.',
    instead: null,
    addresses: ['support'],
  },
  'business-knowledge': {
    name: 'Business knowledge',
    what: 'Texts for the assistant that answers tickets.',
    instead: null,
    addresses: ['business-knowledge'],
  },
  evaluations: {
    name: 'Evaluations',
    what: 'Judging answers of models automatically.',
    instead: 'Judge them in your app, and send the result as the event `$ai_metric` with the id of the trace. It then stands next to the trace.',
    links: [AI],
    addresses: [],
  },
  playground: {
    name: 'Playground',
    what: 'Trying out models and prompts.',
    instead: 'Try them at your provider. Prompts have versions and labels here.',
    links: [{ label: 'Prompts', to: 'ai/prompts' }],
    addresses: [],
  },
  clusters: {
    name: 'Clusters',
    what: 'Traces grouped by what they are about.',
    instead: 'Filter the traces by a property of your own, such as a topic.',
    links: [AI],
    addresses: [],
  },
  reviews: {
    name: 'Reviews and sentiment',
    what: 'Notes of people on traces, and the mood of what users say.',
    instead: 'Send what people think as the event `$ai_feedback`. The tab “Feedback” lists it.',
    links: [{ label: 'Feedback', to: 'ai?view=feedback' }],
    addresses: [],
  },
  skills: {
    name: 'Skills',
    what: 'Texts that tell assistants how to do something.',
    instead: 'Prompts can hold such texts, with versions, and assistants can read them through the API.',
    links: [{ label: 'Prompts', to: 'ai/prompts' }],
    addresses: ['skills'],
  },
  'mcp-analytics': {
    name: 'MCP analytics',
    what: 'How an MCP server of yours is used.',
    instead: 'Make insights of its events. Their names start with `$mcp_`.',
    links: [{ label: 'New insight', to: 'insights/new' }],
    addresses: ['mcp-analytics'],
  },
  'replay-vision': {
    name: 'Replay vision',
    what: 'Letting a model watch recordings.',
    instead: 'Find the recordings that matter with filters.',
    links: [{ label: 'Session replay', to: 'replay' }],
    addresses: ['replay-vision'],
  },
  revenue: {
    name: 'Revenue definitions',
    what: 'The currency, and the events that carry revenue.',
    instead: 'Sum up the property with the amount in an insight.',
    links: [{ label: 'New insight', to: 'insights/new' }],
    addresses: ['data-management/revenue', 'revenue_analytics', 'revenue-analytics', 'revenue_settings'],
  },
  health: {
    name: 'Health',
    what: 'Problems with SDKs and data.',
    instead: 'The list of events shows what arrives, the ingestion warnings what did not, and the property `$lib_version` the versions of the SDKs.',
    links: [{ label: 'Activity', to: 'activity/explore' }, { label: 'Ingestion warnings', to: 'data-management/ingestion-warnings' }],
    addresses: ['health'],
  },
  exports: {
    name: 'Exports',
    what: 'Files that were exported earlier.',
    instead: 'Files download at once here, so there is no list of them.',
    addresses: ['exports'],
  },
}
