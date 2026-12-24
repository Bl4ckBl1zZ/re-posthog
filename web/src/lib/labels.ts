/**
 * Readable names for events and properties that the libraries send by themselves. What people named
 * themselves stays as it is. Only for showing: queries and stored settings always have the raw name.
 */

/** Names whose words do not simply follow from the raw one. */
const EVENTS: Record<string, string> = {
  $$heatmap: 'Heatmap',
  $copy_autocapture: 'Clipboard autocapture',
  $create_alias: 'Alias',
  $csp_violation: 'CSP violation',
  $feature_enrollment_update: 'Feature enrollment',
  $groupidentify: 'Group identify',
  $merge_dangerously: 'Merge',
  $set: 'Set person properties',
  $snapshot: 'Session recording snapshot',
  $mcp_prompt_get: 'MCP prompt fetched',
  $mcp_prompts_list: 'MCP prompts listed',
  $mcp_resource_read: 'MCP resource read',
  $mcp_resources_list: 'MCP resources listed',
  $mcp_tools_list: 'MCP tools listed',
}

const PROPERTIES: Record<string, string> = {
  $current_url: 'Current URL',
  $el_text: 'Element text',
  $exception_functions: 'Exception function',
  $exception_sources: 'Exception source',
  $exception_types: 'Exception type',
  $exception_values: 'Exception message',
  $exception_source: 'Exception capture source',
  $exception_handled: 'Exception was handled',
  $feature_flag_payload: 'Feature flag response payload',
  $feature_flag_reason: 'Feature flag evaluation reason',
  $geoip_city_name: 'City name',
  $geoip_continent_code: 'Continent code',
  $geoip_continent_name: 'Continent name',
  $geoip_country_code: 'Country code',
  $geoip_country_name: 'Country name',
  $geoip_disable: 'GeoIP disabled',
  $geoip_latitude: 'Latitude',
  $geoip_longitude: 'Longitude',
  $geoip_postal_code: 'Postal code',
  $geoip_subdivision_1_code: 'Subdivision 1 code',
  $geoip_subdivision_1_name: 'Subdivision 1 name',
  $geoip_subdivision_2_code: 'Subdivision 2 code',
  $geoip_subdivision_2_name: 'Subdivision 2 name',
  $geoip_subdivision_3_code: 'Subdivision 3 code',
  $geoip_subdivision_3_name: 'Subdivision 3 name',
  $geoip_time_zone: 'Timezone',
  $geoip_accuracy_radius: 'GeoIP detection accuracy radius',
  $geoip_city_confidence: 'GeoIP detection city confidence',
  $geoip_country_confidence: 'GeoIP detection country confidence',
  $group_0: 'Group 1',
  $group_1: 'Group 2',
  $group_2: 'Group 3',
  $group_3: 'Group 4',
  $group_4: 'Group 5',
  $ip: 'IP address',
  $lib: 'Library',
  $lib_version: 'Library version',
  $lib_custom_api_host: 'Library custom API host',
  $lib_version__major: 'Library version (major)',
  $lib_version__minor: 'Library version (minor)',
  $lib_version__patch: 'Library version (patch)',
  $level: 'Severity level',
  $pathname: 'Path name',
  $performance_page_loaded: 'Page loaded',
  $performance_raw: 'Browser performance (deprecated)',
  $process_person_profile: 'Person profile processing flag',
  $raw_user_agent: 'Raw user agent',
  $user_agent: 'Raw user agent',
  $referrer: 'Referrer URL',
  $selected_content: 'Copied content',
  $set: 'Set person properties',
  $set_once: 'Set person properties once',
  $virt_is_bot: 'Is bot',
  $webview_app: 'In-app browser',
  $webview_app_version: 'In-app browser version',
  distinct_id: 'Distinct ID',
  utm_campaign: 'UTM campaign',
  utm_content: 'UTM content',
  utm_medium: 'UTM medium',
  utm_name: 'UTM name',
  utm_source: 'UTM source',
  utm_term: 'UTM term',
}

const PERSON: Record<string, string> = {
  $fbc: 'Facebook click ID (fbc)',
  $fbp: 'Facebook browser ID (fbp)',
  $virt_mrr: 'Total MRR',
  $virt_revenue: 'Total revenue',
  created_at: 'First seen',
  email: 'Email address',
}

const SESSION: Record<string, string> = {
  $end_current_url: 'End URL',
  $entry_current_url: 'Entry URL',
  $exit_current_url: 'Exit URL',
  $last_external_click_url: 'Last external click URL',
  $num_uniq_urls: 'Number of unique URLs',
  $vitals_lcp: 'Web vitals LCP',
  session_id: 'Session ID',
}

const METADATA: Record<string, string> = { distinct_id: 'Distinct ID', event: 'Event', person_id: 'Person ID', person_mode: 'Person mode', timestamp: 'Timestamp' }
const ELEMENT: Record<string, string> = { href: 'Target (href)', selector: 'CSS selector', tag_name: 'Tag name', text: 'Text' }
const LOG: Record<string, string> = { level: 'Console log level', message: 'Console log message' }
const RECORDING: Record<string, string> = {
  click_count: 'Clicks',
  comment_text: 'Comment text',
  console_error_count: 'Errors',
  console_log_level: 'Log level',
  console_log_query: 'Console log',
  keypress_count: 'Key presses',
  mouse_activity_count: 'Mouse activity',
  snapshot_source: 'Platform',
  visited_page: 'Visited page',
}

const WORDS: Record<string, string> = {
  ai: 'AI', api: 'API', cls: 'CLS', csp: 'CSP', cta: 'CTA', fcp: 'FCP', geoip: 'GeoIP', html: 'HTML', http: 'HTTP', id: 'ID', inp: 'INP', ios: 'iOS',
  ip: 'IP', lcp: 'LCP', llm: 'LLM', mcp: 'MCP', ms: '(ms)', os: 'OS', sdk: 'SDK', sql: 'SQL', ui: 'UI', url: 'URL', urls: 'URLs',
  usd: 'USD', utm: 'UTM', wifi: 'WiFi', xpath: 'XPath',
}

/** Ids of clicks on adverts, which have no other name than their own. */
const isClickId = (name: string) => /^(_kx|gad_source|mc_cid|epik|igshid|sccid|li_fat_id|oppref|rdt_cid|[a-z]*cl(id|src)|[a-z]*braid|bfcid)$/.test(name)

const capitalize = (text: string) => text.charAt(0).toUpperCase() + text.slice(1)

/** `$some_page_url` to `Some page URL`. */
function toWords(name: string): string {
  const text = name.replace(/^\$+/, '')
  if (isClickId(text)) return text
  return capitalize(text.split(/_+/).filter(Boolean).map((word) => WORDS[word.toLowerCase()] ?? word).join(' '))
}

const has = <T,>(table: Record<string, T>, name: string): T | undefined => (Object.hasOwn(table, name) ? table[name] : undefined)

/** A name of our own in the middle of a sentence: `Current URL` to `current URL`, but `OS` and `GeoIP` stay. */
const lower = (label: string) => (/^[A-Z][a-z]+(\s|$)/.test(label) ? label.charAt(0).toLowerCase() + label.slice(1) : label)

export function eventLabel(name: string): string {
  const known = has(EVENTS, name)
  if (known !== undefined) return known
  if (!/^\$[a-z]/i.test(name)) return name
  return name.startsWith('$ai_') ? `${toWords(name)} (LLM)` : toWords(name)
}

function eventProperty(name: string): string {
  const known = has(PROPERTIES, name)
  if (known !== undefined) return known
  if (name.startsWith('$feature/')) return `Feature flag: ${name.slice('$feature/'.length)}`
  if (name.startsWith('$session_entry_')) return `Session entry ${eventProperty(`$${name.slice('$session_entry_'.length)}`)}`
  if (name.startsWith('$initial_')) return `Initial ${lower(ofPerson(name.slice('$initial_'.length)))}`
  if (!/^\$[a-z]/i.test(name)) return name
  return name.startsWith('$ai_') ? `${toWords(name)} (LLM)` : toWords(name)
}

/** What `$initial_` stands before has lost its `$`, if it had one. */
const ofPerson = (rest: string) => (has(PROPERTIES, rest) !== undefined || isClickId(rest) ? eventProperty(rest) : eventProperty(`$${rest}`))

/** Taken from the last event of a person, so the name says that it can change. */
const LATEST =
  /^(\$(app_\w+|browser|browser_version|current_url|device_type|geoip_\w+|os|os_name|os_version|pathname|raw_user_agent|referrer|referring_domain|screen_(height|width)|viewport_(height|width)|webview_app(_version)?)|utm_(campaign|content|medium|source|term))$/

/**
 * `kind` is that of the filter or the picker: `event`, `person`, `group`, `session`, `event_metadata`, `element`,
 * `recording` or `log_entry`. Without it, it is a property of an event.
 */
export function propertyLabel(name: string | undefined, kind = 'event'): string {
  // Filters without a key exist in old insights. PostHog ignores them.
  if (name === undefined) return 'No property'
  switch (kind) {
    case 'person':
    case 'person_properties':
      if (LATEST.test(name) || isClickId(name)) return `Latest ${lower(eventProperty(name))}`
      return has(PERSON, name) ?? eventProperty(name)
    case 'person_metadata':
      return has(PERSON, name) ?? name
    case 'session':
    case 'session_properties':
      return has(SESSION, name) ?? (name.startsWith('$') ? toWords(name) : name)
    case 'group':
    case 'group_properties':
      // People write these themselves.
      return name
    case 'event_metadata':
      return has(METADATA, name) ?? name
    case 'element':
    case 'elements':
      return has(ELEMENT, name) ?? name
    case 'recording':
    case 'recordings':
      return has(RECORDING, name) ?? eventProperty(name)
    case 'log_entry':
    case 'logs':
      return has(LOG, name) ?? name
    case 'feature':
    case 'feature_flags':
      return name.replace(/^\$feature\//, '')
    default:
      return eventProperty(name)
  }
}

const DESCRIPTIONS: Record<string, string> = {
  $pageview: 'Someone opened a page of the website, or went to another one inside the app.',
  $pageleave: 'Someone left a page or closed it. Tells how long and how far down it was read.',
  $autocapture: 'A click, a change of a field or a sent form that the library noticed by itself.',
  $rageclick: 'Several quick clicks on the same place, often because nothing happened.',
  $dead_click: 'A click after which nothing on the page changed.',
  $screen: 'Someone opened a screen of a mobile app.',
  $identify: 'An anonymous visitor became a known person.',
  $create_alias: 'Two ids were joined, so that they are one person.',
  $merge_dangerously: 'Two persons were joined, also when both were known already.',
  $groupidentify: 'Properties of a group were set, such as of a company.',
  $set: 'Properties of a person were set, without anything else that happened.',
  $exception: 'An error in the app or on the server.',
  $web_vitals: 'How quickly a page loaded and reacted.',
  $feature_flag_called: 'The app asked for the value of a feature flag.',
  $feature_view: 'Someone saw a feature that is behind a flag.',
  $feature_interaction: 'Someone used a feature that is behind a flag.',
  $feature_enrollment_update: 'Someone joined or left an early access feature.',
  $experiment_exposure: 'Someone saw a variant of an experiment.',
  $opt_in: 'Someone agreed to be measured.',
  $csp_violation: 'The browser blocked something that the security policy of the page does not allow.',
  $copy_autocapture: 'Someone copied or cut text on the page.',
  '$ai_generation': 'A call of a language model, with its cost and time.',
  '$ai_trace': 'A whole conversation or run, with all of its steps.',
  '$ai_span': 'One step of a run that is not a call of a model.',
  '$ai_embedding': 'A call that turns text into numbers.',
  '$ai_feedback': 'What a person said about an answer of the model.',
  '$ai_metric': 'A score for an answer of the model.',
  'survey shown': 'A survey was on the screen.',
  'survey sent': 'Someone answered a survey.',
  'survey dismissed': 'Someone closed a survey without an answer.',
  'Application opened': 'A mobile app was opened.',
  'Application installed': 'A mobile app was opened for the first time.',
  'Application updated': 'A mobile app was opened for the first time in a newer version.',
  'Application backgrounded': 'A mobile app went out of sight.',
}

const PROPERTY_DESCRIPTIONS: Record<string, string> = {
  $current_url: 'The whole address of the page, with everything after `?` and `#`.',
  $pathname: 'The address of the page without the domain, and without what comes after `?`.',
  $host: 'The domain of the page, with the port if there is one.',
  $browser: 'The name of the browser.',
  $os: 'The operating system.',
  $device_type: 'Desktop, mobile or tablet.',
  $referrer: 'The address of the page that led here.',
  $referring_domain: 'The domain of the page that led here.',
  $screen_name: 'The name of the screen of a mobile app.',
  $session_id: 'Everything that a person did without a long break has the same one.',
  $lib: 'The library that sent the event.',
  $ip: 'The address of the network that the event came from.',
  $geoip_country_name: 'Where the event came from, found by the IP address.',
  $geoip_city_name: 'Where the event came from, found by the IP address. Often only close to it.',
  $session_duration: 'Seconds from the first to the last event of the session.',
  $channel_type: 'How the session began: by a search, an advert, a link, and so on.',
  $is_bounce: 'Whether the session had one page only, and nothing was done there.',
  utm_source: 'Which site or newsletter sent the person here, as written in the link.',
  utm_medium: 'Which kind of link it was, such as `email` or `cpc`.',
  utm_campaign: 'Which campaign the link belongs to.',
}

const EXAMPLES: Record<string, string[]> = {
  $current_url: ['https://example.com/pricing?plan=team'],
  $pathname: ['/pricing', '/account/settings'],
  $host: ['example.com', 'localhost:8000'],
  $browser: ['Chrome', 'Safari', 'Firefox'],
  $browser_version: ['131', '18.1'],
  $os: ['Windows', 'macOS', 'Android'],
  $device_type: ['Desktop', 'Mobile', 'Tablet'],
  $referrer: ['https://search.example.com/', '$direct'],
  $referring_domain: ['search.example.com', '$direct'],
  $screen_name: ['Home', 'Checkout'],
  $lib: ['web', 'ios', 'python'],
  $ip: ['203.0.113.7'],
  $geoip_country_name: ['Germany', 'Japan'],
  $geoip_country_code: ['DE', 'JP'],
  $geoip_city_name: ['Berlin', 'Osaka'],
  $session_duration: ['30', '146'],
  $channel_type: ['Direct', 'Organic Search', 'Referral'],
  $is_bounce: ['true', 'false'],
  utm_source: ['newsletter', 'google'],
  utm_medium: ['email', 'cpc'],
  utm_campaign: ['spring sale'],
}

/** Values that a property of the libraries can have. */
export const examplesOf = (name: string): readonly string[] => has(EXAMPLES, name) ?? []

/** One sentence about an event that the libraries send by themselves. */
export const describeEvent = (name: string): string | undefined => has(DESCRIPTIONS, name)
/** The same for a property. */
export const describeProperty = (name: string): string | undefined => has(PROPERTY_DESCRIPTIONS, name)

const words = (search: string) => search.toLowerCase().split(/\s+/).filter(Boolean)
/** Whether every word is in the raw or in the readable name. */
export function fitsSearch(search: string, ...names: string[]): boolean {
  const text = names.join(' ').toLowerCase()
  return words(search).every((word) => text.includes(word))
}

/**
 * Raw names whose readable one has all words of `search`, while the raw one has not. The server knows only raw names,
 * so it would not find these.
 */
function hiddenNames(tables: Record<string, string>[], search: string, splits: boolean): string[] {
  if (search.trim() === '') return []
  const isFound = (name: string) =>
    splits ? words(search).every((word) => name.toLowerCase().includes(word)) : name.toLowerCase().includes(search.trim().toLowerCase())
  return tables
    .flatMap((table) => Object.entries(table))
    .filter(([name, label]) => fitsSearch(search, label) && !isFound(name))
    .map(([name]) => name)
}

/** Of events that the libraries send, for a search by their readable names. The server takes the search as one text. */
export function hiddenEventNames(search: string): string[] {
  const known = Object.fromEntries(Object.keys(DESCRIPTIONS).map((name) => [name, eventLabel(name)]))
  return hiddenNames([{ ...known, ...EVENTS }], search, false).slice(0, 3)
}
export const hiddenPropertyNames = (search: string): string[] => hiddenNames([PROPERTIES], search, true).slice(0, 30)
