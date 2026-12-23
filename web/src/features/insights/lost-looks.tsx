import LOOKS from './lost-looks.json'

interface Look {
  what: string
  same?: unknown[]
  only_with?: string
}
type Json = Record<string, unknown>

/** Objects inside a query that hold looks, by their key, with their name in PostHog's schema. */
const OBJECTS: Record<string, string> = {
  trendsFilter: 'TrendsFilter',
  funnelsFilter: 'FunnelsFilter',
  retentionFilter: 'RetentionFilter',
  pathsFilter: 'PathsFilter',
  stickinessFilter: 'StickinessFilter',
  lifecycleFilter: 'LifecycleFilter',
  goalLines: 'GoalLine',
  chartSettings: 'ChartSettings',
  leftYAxisSettings: 'YAxisSettings',
  rightYAxisSettings: 'YAxisSettings',
  heatmap: 'HeatmapSettings',
  tableSettings: 'TableSettings',
  display: 'ChartSettingsDisplay',
  formatting: 'ChartSettingsFormatting',
}
/** On the way to those. */
const BETWEEN = ['source', 'xAxis', 'yAxis', 'columns', 'settings']

const isObject = (value: unknown): value is Json => typeof value === 'object' && value !== null && !Array.isArray(value)
const isBlank = (value: unknown) =>
  value === undefined || value === null || value === '' || (typeof value === 'object' && Object.keys(value).length === 0)

/** What a query from PostHog asks for and nothing here draws, in words. The converter of the copy counts the same. */
export function lostLooks(query: unknown): string[] {
  const found = new Set<string>()
  const visit = (value: unknown, name: string | undefined) => {
    if (Array.isArray(value)) for (const one of value) visit(one, name)
    if (!isObject(value)) return
    const looks: Record<string, Look> = (name !== undefined && (LOOKS as Record<string, Record<string, Look>>)[name]) || {}
    for (const [key, inner] of Object.entries(value)) {
      const look = Object.hasOwn(looks, key) ? looks[key] : undefined
      const isUsed = look?.only_with === undefined || value[look.only_with] === true
      if (look && isUsed && !isBlank(inner) && !look.same?.includes(inner)) found.add(look.what)
      // SQL charts draw any colour, trends only those of our palette.
      if (key === 'resultCustomizations' && isObject(inner)) {
        if (name !== 'ChartSettings') visit(Object.values(inner), 'ResultCustomizationByValue')
      } else if (Object.hasOwn(OBJECTS, key)) visit(inner, OBJECTS[key])
      else if (BETWEEN.includes(key)) visit(inner, isObject(inner) && typeof inner.kind === 'string' ? inner.kind : undefined)
    }
  }
  visit(query, isObject(query) && typeof query.kind === 'string' ? query.kind : undefined)
  return [...found].sort()
}

/** Small, since the results are the same: only how they are drawn differs. */
export function LostLooks({ query }: { query: unknown }) {
  const looks = lostLooks(query)
  if (looks.length === 0) return null
  return (
    <details className="text-muted">
      <summary className="cursor-pointer">
        {looks.length === 1 ? 'One setting' : `${looks.length} settings`} from PostHog without an effect here
      </summary>
      <p className="mt-1">The results are the same. What looks different:</p>
      <ul className="list-disc pl-5">
        {looks.map((look) => (
          <li key={look}>{look}</li>
        ))}
      </ul>
    </details>
  )
}
