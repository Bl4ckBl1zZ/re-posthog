const BROWSERS: [RegExp, string][] = [
  [/Edg(?:e|A|iOS)?\/(\d+)/, 'Edge'],
  [/OPR\/(\d+)/, 'Opera'],
  [/SamsungBrowser\/(\d+)/, 'Samsung Internet'],
  [/(?:Firefox|FxiOS)\/(\d+)/, 'Firefox'],
  [/(?:Chrome|CriOS)\/(\d+)/, 'Chrome'],
  [/Version\/(\d+).*Safari/, 'Safari'],
]
const SYSTEMS: [RegExp, string][] = [
  [/iPhone|iPad/, 'iOS'],
  [/Android/, 'Android'],
  [/Windows/, 'Windows'],
  [/CrOS/, 'ChromeOS'],
  [/Mac OS X/, 'macOS'],
  [/Linux/, 'Linux'],
]

/** `Chrome 143 on Windows`. */
export function describeDevice(userAgent: string): string {
  const { browser, version, system } = readDevice(userAgent)
  const name = browser && `${browser} ${version}`.trim()
  if (name && system) return `${name} on ${system}`
  return name ?? system ?? (userAgent.slice(0, 40) || 'Unknown device')
}

/** Order matters: most browsers also name others. */
export function readDevice(userAgent: string): { browser?: string; version: string; system?: string } {
  const system = SYSTEMS.find(([pattern]) => pattern.test(userAgent))?.[1]
  const known = system === undefined ? {} : { system }
  for (const [pattern, name] of BROWSERS) {
    const match = pattern.exec(userAgent)
    if (match) return { ...known, browser: name, version: match[1] ?? '' }
  }
  return { ...known, version: '' }
}
