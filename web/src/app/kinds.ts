import {
  Bug,
  Building2,
  ChartLine,
  CirclePlay,
  ClipboardList,
  DatabaseBackup,
  File,
  FlaskConical,
  Folder,
  LayoutDashboard,
  ListVideo,
  type LucideIcon,
  MessageSquareText,
  MousePointerClick,
  Send,
  Tag,
  TestTubeDiagonal,
  Timer,
  ToggleRight,
  UserRound,
  Users,
  Zap,
} from 'lucide-react'

/** A kind of thing that people make. The names are those of PostHog, and of `crates/product/src/search.rs`. */
export interface Kind {
  type: string
  /** One of them: "Feature flag". */
  one: string
  many: string
  icon: LucideIcon
  /** Its page, below the project. */
  path: (ref: string, name: string) => string
  /** Its list, with what was searched for. */
  list: (search: string) => string
  /** The page for a new one. */
  create?: string
  /** Can lie in a folder. */
  inFolders?: boolean
  /** Other names for it, as in `is:flag`. */
  aliases?: string[]
}

const withSearch = (path: string, key: string) => (search: string) =>
  search === '' ? path : `${path}${path.includes('?') ? '&' : '?'}${key}=${encodeURIComponent(search)}`

/** In the order of lists. To find a new kind everywhere, add it here and to `ENTITIES` on the server. */
export const KINDS: Kind[] = [
  { type: 'dashboard', one: 'Dashboard', many: 'Dashboards', icon: LayoutDashboard, path: (id) => `dashboard/${id}`, list: withSearch('dashboard', 'search'), create: 'dashboard?new=true', inFolders: true },
  { type: 'insight', one: 'Insight', many: 'Insights', icon: ChartLine, path: (id) => `insights/${id}`, list: withSearch('insights', 'search'), create: 'insights/new', inFolders: true, aliases: ['chart', 'graph'] },
  { type: 'feature_flag', one: 'Feature flag', many: 'Feature flags', icon: ToggleRight, path: (id) => `feature_flags/${id}`, list: withSearch('feature_flags', 'search'), create: 'feature_flags/new', inFolders: true, aliases: ['flag'] },
  { type: 'cohort', one: 'Cohort', many: 'Cohorts', icon: Users, path: (id) => `cohorts/${id}`, list: withSearch('cohorts', 'search'), create: 'cohorts/new', inFolders: true },
  { type: 'action', one: 'Action', many: 'Actions', icon: MousePointerClick, path: (id) => `actions/${id}`, list: withSearch('actions', 'search'), create: 'actions/new', inFolders: true },
  { type: 'session_recording_playlist', one: 'Collection', many: 'Collections', icon: ListVideo, path: (id) => `replay/playlists/${id}`, list: withSearch('replay/playlists', 'search'), create: 'replay/playlists?new=true', inFolders: true, aliases: ['collection', 'playlist', 'playlists'] },
  { type: 'experiment', one: 'Experiment', many: 'Experiments', icon: TestTubeDiagonal, path: (id) => `experiments/${id}`, list: withSearch('experiments', 'search'), create: 'experiments/new', inFolders: true },
  { type: 'survey', one: 'Survey', many: 'Surveys', icon: ClipboardList, path: (id) => `surveys/${id}`, list: withSearch('surveys', 'search'), create: 'surveys/new', inFolders: true },
  { type: 'early_access_feature', one: 'Early access feature', many: 'Early access', icon: FlaskConical, path: (id) => `early_access_features/${id}`, list: withSearch('early_access_features', 'search'), create: 'early_access_features/new', inFolders: true, aliases: ['early_access'] },
  { type: 'destination', one: 'Destination', many: 'Destinations', icon: Send, path: (id) => `destinations/${id}`, list: withSearch('destinations', 'search'), create: 'destinations/new', inFolders: true, aliases: ['hog_function', 'webhook'] },
  { type: 'batch_export', one: 'Batch export', many: 'Batch exports', icon: DatabaseBackup, path: (id) => `batch_exports/${id}`, list: withSearch('destinations?tab=exports', 'search'), create: 'batch_exports/new', aliases: ['export'] },
  { type: 'error_tracking_issue', one: 'Error', many: 'Errors', icon: Bug, path: (id) => `error_tracking/${id}`, list: withSearch('error_tracking', 'search'), aliases: ['error', 'issue'] },
  { type: 'prompt', one: 'Prompt', many: 'Prompts', icon: MessageSquareText, path: (id) => `ai/prompts/${id}`, list: withSearch('ai/prompts', 'search'), create: 'ai/prompts/new' },
  { type: 'event_definition', one: 'Event', many: 'Events', icon: Zap, path: (id) => `data-management/events/${id}`, list: withSearch('data-management/events', 'q'), aliases: ['event'] },
  { type: 'property_definition', one: 'Property', many: 'Properties', icon: Tag, path: (id) => `data-management/properties/${id}`, list: withSearch('data-management/properties', 'q'), aliases: ['property'] },
]

export const FOLDER_KINDS = KINDS.filter(({ inFolders }) => inFolders)

const BY_NAME = new Map(KINDS.flatMap((kind) => [kind.type, ...(kind.aliases ?? [])].map((name) => [name, kind] as const)))

/** Also by its other names, such as `flag`. */
export const kindOf = (type: string): Kind | undefined => BY_NAME.get(type)
/** The name that the server knows. Pages, persons and others stay as they are. */
export const typeOf = (type: string): string => kindOf(type)?.type ?? type

/** What can be starred or opened, but is not searched like the kinds above. */
const OTHERS: Record<string, LucideIcon> = {
  folder: Folder,
  group: Building2,
  page: File,
  person: UserRound,
  session: Timer,
  session_recording: CirclePlay,
}
export const iconOf = (type: string): LucideIcon => kindOf(type)?.icon ?? OTHERS[type] ?? File
