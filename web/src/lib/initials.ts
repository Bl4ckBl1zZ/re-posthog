/** At most two letters for somebody without a picture. */
export function initials(name: string): string {
  const words = name.split(/[\s@._-]+/).filter(Boolean)
  return ((words[0]?.charAt(0) ?? '?') + (words.length > 1 ? (words[1]?.charAt(0) ?? '') : '')).toUpperCase()
}
