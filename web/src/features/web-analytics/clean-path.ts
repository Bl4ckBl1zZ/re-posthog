import type { PathCleaning } from '@/features/settings/api'

/**
 * The replacements of the project in the browser, for paths that did not come from a query. A rule that only the server
 * understands is left out.
 */
export function pathCleaner(rules: readonly PathCleaning[]): (path: string) => string {
  const steps = rules.flatMap(({ regex, alias = '' }) => {
    try {
      // The server writes groups as `\1`, and `$` is only a letter for it.
      const to = alias.replaceAll('$', '$$$$').replace(/\\(\d)/g, (_, group: string) => (group === '0' ? '$&' : `$${group}`))
      return [{ from: new RegExp(regex, 'g'), to }]
    } catch {
      return []
    }
  })
  return (path) => steps.reduce((text, { from, to }) => text.replace(from, to), path)
}
