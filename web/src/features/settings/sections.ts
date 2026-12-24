import type { ProjectPath } from '@/app/nav'

/** A part of a page with a title. `id` is in the address behind `#`. */
export interface SettingItem {
  id: string
  title: string
  keywords?: string
}

export interface Section {
  level: 'Project' | 'Organisation' | 'You'
  /** Sections of products stand below one entry that opens and closes. */
  group?: 'Products'
  label: string
  to: ProjectPath
  /** Of the section itself, for the command palette. */
  keywords: string
  /** Empty for a page that belongs to another part of the app. */
  settings: SettingItem[]
}

type InSettings<Path> = Path extends `/project/$teamId/settings/${infer Page}` ? Page : never
/** A page that does not exist does not compile. */
const at = (page: InSettings<ProjectPath>): ProjectPath => `/project/$teamId/settings/${page}`

/** The settings menu, in PostHog's order. Danger zones come last. */
export const SECTIONS: Section[] = [
  {
    level: 'Project',
    label: 'General',
    to: at('install'),
    keywords: 'install token sdk',
    settings: [
      { id: 'variables', title: 'Project token & ID', keywords: 'project api key host replace reset' },
      { id: 'snippet', title: 'SDK setup', keywords: 'install snippet javascript python node' },
    ],
  },
  {
    level: 'Project',
    label: 'Customization',
    to: at('project'),
    keywords: 'project settings',
    settings: [
      { id: 'display-name', title: 'Project details', keywords: 'name logo picture tags rename' },
      { id: 'environments', title: 'Environments', keywords: 'staging production' },
      { id: 'date-and-time', title: 'Date & time', keywords: 'time zone timezone week start day' },
      { id: 'internal-user-filtering', title: 'Filter out internal and test users', keywords: 'accounts existing insights' },
      { id: 'dropped-events', title: 'Events that are not stored', keywords: 'drop filter old events' },
      { id: 'base-currency', title: 'Base currency', keywords: 'revenue money' },
    ],
  },
  {
    level: 'Project',
    group: 'Products',
    label: 'Error tracking',
    to: at('error-tracking'),
    keywords: 'exceptions',
    settings: [
      { id: 'error-tracking-exception-autocapture', title: 'Exception autocapture', keywords: 'errors' },
      { id: 'error-tracking-configuration', title: 'Rules and source maps', keywords: 'grouping assignment suppression symbol sets' },
    ],
  },
  {
    level: 'Project',
    group: 'Products',
    label: 'Experiments',
    to: at('experiments'),
    keywords: 'a/b test',
    settings: [
      { id: 'environment-experiment-stats-method', title: 'Default statistical method', keywords: 'bayesian frequentist' },
      { id: 'environment-experiment-confidence-level', title: 'Default confidence level', keywords: 'credible interval significance' },
      { id: 'environment-experiment-matured-users', title: 'Default conversion window filter', keywords: 'matured users' },
    ],
  },
  {
    level: 'Project',
    group: 'Products',
    label: 'Feature flags',
    to: at('feature-flags'),
    keywords: 'flags',
    settings: [{ id: 'feature-flags-interface', title: 'Flag persistence', keywords: 'across authentication steps' }],
  },
  { level: 'Project', group: 'Products', label: 'Logs', to: '/project/$teamId/logs/settings', keywords: 'log retention drop', settings: [] },
  {
    level: 'Project',
    group: 'Products',
    label: 'Product analytics',
    to: at('product-analytics'),
    keywords: 'charts insights',
    settings: [
      { id: 'data-theme', title: 'Chart color themes', keywords: 'colours palette' },
      { id: 'persons-on-events', title: 'Person properties mode', keywords: 'current properties query time' },
      { id: 'person-display-name', title: 'Person display name', keywords: 'people email username' },
      { id: 'path-cleaning', title: 'Path cleaning rules', keywords: 'url regex pages' },
      { id: 'project-events-retention', title: 'Events retention', keywords: 'delete keep days old events' },
      { id: 'human-friendly-comparison-periods', title: 'Human friendly comparison periods', keywords: 'compare month year' },
    ],
  },
  {
    level: 'Project',
    group: 'Products',
    label: 'Session replay',
    to: at('recordings'),
    keywords: 'recordings',
    // The page belongs to session replay. Its parts have these titles, and the ids are made of them.
    settings: [
      { id: 'session-replay', title: 'Session replay', keywords: 'record user sessions recordings turn on' },
      { id: 'log-capture', title: 'Log capture', keywords: 'console messages' },
      { id: 'canvas-capture', title: 'Canvas capture', keywords: 'charts maps games' },
      { id: 'network-capture', title: 'Network capture', keywords: 'requests performance' },
      { id: 'network-headers-and-payloads', title: 'Network headers and payloads', keywords: 'bodies requests' },
      { id: 'authorized-domains', title: 'Authorized domains', keywords: 'sites urls' },
      { id: 'recording-conditions', title: 'Recording conditions', keywords: 'triggers url event flag sampling minimum length' },
      { id: 'data-retention', title: 'Data retention', keywords: 'days keep delete old recordings' },
      { id: 'privacy-and-masking', title: 'Privacy and masking', keywords: 'mask text inputs' },
    ],
  },
  {
    level: 'Project',
    group: 'Products',
    label: 'Surveys',
    to: at('surveys'),
    keywords: 'popup feedback',
    settings: [{ id: 'surveys-interface', title: 'Surveys', keywords: 'enable popover' }],
  },
  {
    level: 'Project',
    group: 'Products',
    label: 'Web analytics',
    to: at('web-analytics'),
    keywords: 'visitors',
    settings: [
      { id: 'web-analytics-authorized-urls', title: 'Web analytics domains', keywords: 'web addresses app urls authorized toolbar' },
      { id: 'channel-type', title: 'Custom channel type', keywords: 'utm source medium referrer' },
      { id: 'cookieless-server-hash-mode', title: 'Cookieless tracking', keywords: 'cookies privacy hash' },
      { id: 'web-vitals-autocapture', title: 'Web vitals autocapture', keywords: 'lcp cls fcp inp speed' },
    ],
  },
  {
    level: 'Project',
    label: 'Access control',
    to: at('access-control'),
    keywords: 'private project',
    settings: [{ id: 'who-has-access', title: 'Who has access', keywords: 'private open members administrators roles permissions' }],
  },
  {
    level: 'Project',
    label: 'Activity logs',
    to: at('activity'),
    keywords: 'audit log history changes who',
    settings: [{ id: 'activity-log-settings', title: 'Activity logs', keywords: 'export csv' }],
  },
  {
    level: 'Project',
    label: 'Autocapture',
    to: at('autocapture'),
    keywords: 'clicks',
    settings: [
      { id: 'autocapture', title: 'Autocapture', keywords: 'clicks form changes pageviews' },
      { id: 'web-vitals', title: 'Web vitals autocapture', keywords: 'lcp cls fcp inp performance' },
      { id: 'dead-clicks-autocapture', title: 'Dead clicks autocapture', keywords: 'rage clicks' },
    ],
  },
  {
    level: 'Project',
    label: 'Privacy',
    to: at('privacy'),
    keywords: 'gdpr personal data',
    settings: [
      { id: 'datacapture', title: 'IP data capture configuration', keywords: 'ip address anonymize' },
      { id: 'person-processing', title: 'Person profiles', keywords: 'anonymous do not store persons' },
    ],
  },
  {
    level: 'Project',
    label: 'Project secret API keys',
    to: at('server-keys'),
    keywords: 'server key feature flags local evaluation',
    settings: [{ id: 'environment-secret-api-keys', title: 'Project secret API keys', keywords: 'roll edit phs' }],
  },
  {
    level: 'Project',
    label: 'Danger zone',
    to: at('danger-zone'),
    keywords: 'delete move project',
    settings: [
      { id: 'project-move', title: 'Move project', keywords: 'organisation transfer' },
      { id: 'project-delete', title: 'Delete project', keywords: 'remove' },
    ],
  },
  {
    level: 'Organisation',
    label: 'General',
    to: at('organization'),
    keywords: 'organisation organization settings',
    settings: [
      { id: 'organization-display-name', title: 'Name & logo', keywords: 'rename picture' },
      { id: 'organization-id', title: 'Organisation ID', keywords: 'copy' },
      { id: 'organization-ip-anonymization-default', title: 'IP data capture default', keywords: 'ip address new projects' },
      { id: 'organization-member-notice', title: 'Member notice', keywords: 'banner message everybody' },
    ],
  },
  {
    level: 'Organisation',
    label: 'Authentication',
    to: at('organization-authentication'),
    keywords: 'sign in domains',
    settings: [{ id: 'authentication-domains', title: 'Authentication domains', keywords: 'e-mail only let in' }],
  },
  {
    level: 'Organisation',
    label: 'Members',
    to: at('members'),
    keywords: 'people team users roles',
    settings: [
      { id: 'invites', title: 'Pending invites', keywords: 'invite link send again' },
      { id: 'members', title: 'Organisation members', keywords: 'level role project access csv' },
      { id: 'enforce-2fa', title: 'Two-factor authentication', keywords: '2fa enforce second factor' },
      { id: 'invite-settings', title: 'Invite settings', keywords: 'members can invite create projects' },
    ],
  },
  {
    level: 'Organisation',
    label: 'Security',
    to: at('organization-security'),
    keywords: 'public sharing rights',
    settings: [
      { id: 'organization-security', title: 'Security', keywords: 'publicly shared resources links dashboards' },
      { id: 'organization-personal-api-keys', title: 'Personal API key access', keywords: 'members use keys' },
    ],
  },
  {
    level: 'Organisation',
    label: 'Delete organisation',
    to: at('organization-danger-zone'),
    keywords: 'danger zone',
    settings: [{ id: 'organization-delete', title: 'Delete organisation', keywords: 'remove leave' }],
  },
  {
    level: 'You',
    label: 'Profile',
    to: at('account'),
    keywords: 'your account',
    settings: [
      { id: 'profile-picture', title: 'Profile picture', keywords: 'avatar photo' },
      { id: 'details', title: 'Details', keywords: 'name e-mail address' },
      { id: 'change-password', title: 'Change password', keywords: 'forgot' },
      { id: '2fa', title: 'Two-factor authentication', keywords: 'second factor backup codes authenticator' },
      { id: 'login-sessions', title: 'Web sessions', keywords: 'devices sign out everywhere' },
    ],
  },
  {
    level: 'You',
    label: 'Customization',
    to: at('customization'),
    keywords: 'appearance',
    settings: [{ id: 'theme', title: 'Theme', keywords: 'dark light mode' }],
  },
  {
    level: 'You',
    label: 'Notifications',
    to: at('notifications'),
    keywords: 'mails',
    settings: [{ id: 'notifications', title: 'Notifications', keywords: 'e-mail digest weekly mentions issue assigned pipeline' }],
  },
  {
    level: 'You',
    label: 'Personal API keys',
    to: at('api-keys'),
    keywords: 'token rest',
    settings: [{ id: 'personal-api-keys', title: 'Personal API keys', keywords: 'scopes roll expiry phx' }],
  },
  {
    level: 'You',
    label: 'Delete account',
    to: at('account-danger-zone'),
    keywords: 'danger zone',
    settings: [{ id: 'user-delete', title: 'Delete account', keywords: 'remove leave' }],
  },
  {
    group: 'You',
    label: 'Connected apps',
    to: at('connected-apps'),
    keywords: 'oauth mcp assistant claude cursor codex chatgpt revoke',
    settings: [{ id: 'connected-apps', title: 'Connected apps' }],
  },
]

/** `Organisation members`, with the section and the anchor, for every setting there is. */
export const ALL_SETTINGS = SECTIONS.flatMap((section) => section.settings.map((setting) => ({ ...setting, section })))

/** Sections with a setting that has all the words, and those settings. */
export function searchSettings(text: string): { section: Section; settings: SettingItem[] }[] {
  const words = text.toLowerCase().split(/\s+/).filter(Boolean)
  const fits = (...parts: (string | undefined)[]) => {
    const all = parts.join(' ').toLowerCase()
    return words.every((word) => all.includes(word))
  }
  return SECTIONS.flatMap((section) => {
    const settings = section.settings.filter((setting) => fits(section.label, section.level, setting.title, setting.keywords))
    if (settings.length > 0) return [{ section, settings }]
    // A page of another part of the app has no settings that are known here.
    if (section.settings.length > 0 || !fits(section.label, section.level, section.keywords)) return []
    return [{ section, settings: [{ id: '', title: section.label }] }]
  })
}
