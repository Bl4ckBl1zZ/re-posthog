/** What a value says about someone, and so where its picture is. */
export type IconKind = 'browser' | 'system' | 'device' | 'country' | 'app'

const KINDS: Record<string, IconKind> = {
  browser: 'browser',
  os: 'system',
  os_name: 'system',
  device_type: 'device',
  geoip_country_code: 'country',
  geoip_country_name: 'country',
  webview_app: 'app',
}

/** The kind of a property, also of the one that a person or a session began with. */
export function iconKindOf(property: string | null | undefined): IconKind | null {
  const name = /^\$(?:virt_)?(?:initial_|entry_|end_)?(\w+)$/.exec(property ?? '')?.[1]
  return name !== undefined && Object.hasOwn(KINDS, name) ? KINDS[name]! : null
}

/** By the first two letters or the name of a file. `no-inline`: each is a file of its own, which a browser only loads when it is shown. */
const byName = (files: Record<string, string>) =>
  new Map(Object.entries(files).map(([path, address]) => [path.slice(path.lastIndexOf('/') + 1).replace(/\.\w+$/, ''), address]))
// `exhaustive` since they are in node_modules.
const FLAGS = byName(import.meta.glob<string>('../../node_modules/flag-icons/flags/4x3/[a-z][a-z].svg', { query: '?no-inline', import: 'default', eager: true, exhaustive: true }))
const LOGOS = byName(import.meta.glob<string>('./logos/*.{svg,png}', { query: '?no-inline', import: 'default', eager: true }))

/** The first that fits counts: many browsers have the name of another one in theirs. */
const NAMES: Record<'browser' | 'system' | 'app', readonly (readonly [RegExp, string])[]> = {
  browser: [
    [/samsung/, 'samsung-internet'],
    [/opera mini/, 'opera-mini'],
    [/^op(era|r)\b/, 'opera'],
    [/\bedge?\b/, 'edge'],
    [/internet explorer|^ie\b/, 'internet-explorer'],
    [/duckduckgo/, 'duckduckgo'],
    [/brave/, 'brave'],
    [/vivaldi/, 'vivaldi'],
    [/yandex/, 'yandex'],
    [/\bsilk\b/, 'silk'],
    [/^uc\b|ucbrowser/, 'uc'],
    [/^tor\b/, 'tor'],
    [/konqueror/, 'kde'],
    [/facebook/, 'facebook'],
    [/instagram/, 'instagram'],
    [/google search/, 'google'],
    [/chromium/, 'chromium'],
    [/chrome/, 'chrome'],
    [/firefox|mozilla/, 'firefox'],
    [/safari/, 'safari'],
    [/^android/, 'android'],
  ],
  system: [
    [/^win/, 'windows'],
    [/^(mac|os x|ios|ipad|iphone|watchos|tvos|visionos|darwin)/, 'apple'],
    [/^(chrome ?os|chromium ?os|cros)\b/, 'chrome'],
    [/^android/, 'android'],
    [/ubuntu/, 'ubuntu'],
    [/debian/, 'debian'],
    [/fedora/, 'fedora'],
    [/^arch\b/, 'arch'],
    [/\bmint\b/, 'mint'],
    [/centos/, 'centos'],
    [/red ?hat/, 'redhat'],
    [/freebsd/, 'freebsd'],
    [/linux/, 'linux'],
  ],
  app: [
    [/messenger/, 'messenger'],
    [/facebook|^fb/, 'facebook'],
    [/instagram/, 'instagram'],
    [/linkedin/, 'linkedin'],
    [/twitter|^x$/, 'twitter'],
    [/tiktok/, 'tiktok'],
    [/pinterest/, 'pinterest'],
    [/whatsapp/, 'whatsapp'],
    [/reddit/, 'reddit'],
    [/slack/, 'slack'],
    [/telegram/, 'telegram'],
    [/discord/, 'discord'],
    [/duckduckgo/, 'duckduckgo'],
    [/google/, 'google'],
  ],
}

const regions = new Intl.DisplayNames('en', { type: 'region', fallback: 'code' })
/** English name of a country, or what was given if it is none. */
export function countryNameOf(code: string): string {
  try {
    return regions.of(code.toUpperCase()) ?? code
  } catch {
    return code
  }
}

let codes: Map<string, string> | null = null
/** Two letters from two letters or an English name. */
function countryOf(value: string): string {
  if (value.length === 2) return value.toLowerCase()
  codes ??= new Map([...FLAGS.keys()].map((code) => [countryNameOf(code).toLowerCase(), code]))
  return codes.get(value.toLowerCase()) ?? ''
}

/** The logo that fits a name, `apple` for the one that takes the colour of the text. */
export function logoOf(kind: 'browser' | 'system' | 'app', value: string): string | null {
  const name = value.trim().toLowerCase()
  return NAMES[kind].find(([pattern]) => pattern.test(name))?.[1] ?? null
}

export const logoFile = (name: string) => LOGOS.get(name)
/** `xx` is an empty one. */
export const flagFile = (value: string) => {
  const code = countryOf(value.trim())
  return code === 'xx' ? undefined : FLAGS.get(code)
}
