/** `1:02:03` or `2:03`. */
export function formatClock(seconds: number): string {
  const whole = Math.max(0, Math.floor(seconds))
  const [h, m, s] = [Math.floor(whole / 3600), Math.floor(whole / 60) % 60, whole % 60]
  const two = (value: number) => String(value).padStart(2, '0')
  return h > 0 ? `${h}:${two(m)}:${two(s)}` : `${m}:${two(s)}`
}

/** Without the part that is the same everywhere, if there is a path. */
export function shortUrl(url: string | null): string {
  if (!url) return ''
  if (!URL.canParse(url)) return url
  const { host, pathname, search, hash, protocol } = new URL(url)
  if (!protocol.startsWith('http')) return url
  return pathname === '/' && search === '' && hash === '' ? host : `${pathname}${search}${hash}`
}
