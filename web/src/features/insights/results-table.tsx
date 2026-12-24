import { ChevronDown, Pencil } from 'lucide-react'
import { useMemo, useState } from 'react'

import { breakdownLabel, formatShare, formatValue, seriesKey, seriesNames, slotColor, slots, type StickinessResult, type TrendResult } from '@/charts'
import { Badge } from '@/components/badge'
import { IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { Menu, MenuChoice } from '@/components/menu'
import { Popover } from '@/components/popover'
import { breakdownsOf } from '@/components/series/breakdown'
import { PickBox } from '@/components/switch'
import { WithIcon } from '@/components/value-icon'
import { colorLook } from '@/features/sql/looks'
import { propertyLabel } from '@/lib/labels'

import { type Actors, stickinessActors, trendActors } from './actors'
import { breakdownIcons } from './breakdown-icons'
import { ColorMenu } from './color-menu'
import { type DetailColumn, DetailsCard, detailsData, DetailsTable, NumberButton } from './details-table'
import type { HiddenSeries } from './hidden'
import { formatOf } from './insight-result'
import { customizationsOf, customize, slotOf, withLooks } from './looks'
import { displayOf, formulasOf, type InsightQuery, isTotal, without } from './query'
import { useOwnColors } from './themes'

type Sum = 'total' | 'average' | 'median'
const SUMS: { value: Sum; label: string }[] = [
  { value: 'total', label: 'Total sum' },
  { value: 'average', label: 'Average' },
  { value: 'median', label: 'Median' },
]
/** The newest periods come first into view, and the others with a button. */
const COLUMNS = 100

type Result = TrendResult | StickinessResult
interface Row {
  index: number
  result: Result
  key: string
}

/** Trends and stickiness with a list of series have it. */
export const hasResultsTable = (query: InsightQuery): boolean =>
  query.kind === 'StickinessQuery'
    ? query.stickinessFilter?.display !== 'ActionsTable'
    : query.kind === 'TrendsQuery' && !['BoldNumber', 'Metric', 'ActionsTable', 'BoxPlot', 'CalendarHeatmap', 'TwoDimensionalHeatmap'].includes(displayOf(query))

export function sumOf(result: Pick<TrendResult, 'data' | 'count' | 'aggregated_value'>, sum: Sum, isWhole: boolean): number | null {
  if (isWhole) return result.aggregated_value === undefined ? result.count : result.aggregated_value
  const known = result.data.filter((value) => value !== null)
  if (known.length === 0) return null
  if (sum === 'median') {
    const sorted = known.toSorted((a, b) => a - b)
    const middle = Math.floor(sorted.length / 2)
    return sorted.length % 2 === 1 ? sorted[middle]! : (sorted[middle - 1]! + sorted[middle]!) / 2
  }
  const total = known.reduce((all, value) => all + value, 0)
  return sum === 'average' ? total / known.length : total
}

const FORMS: Record<string, Intl.DateTimeFormat> = {
  month: new Intl.DateTimeFormat('en-GB', { month: 'short', year: 'numeric', timeZone: 'UTC' }),
  day: new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'short', timeZone: 'UTC' }),
  hour: new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit', timeZone: 'UTC' }),
}
/** "24 Dec" or "24 Dec, 14:00", in the clock of the result. */
export function headOf(day: string, interval: string | undefined): string {
  const date = new Date(`${day.length === 10 ? `${day}T00:00:00` : day.slice(0, 19).replace(' ', 'T')}Z`)
  if (Number.isNaN(date.getTime())) return day
  return FORMS[interval === 'month' ? 'month' : interval === 'hour' || interval === 'minute' ? 'hour' : 'day']!.format(date)
}

export interface ResultsTableProps {
  query: InsightQuery
  /** Only while somebody edits: choices are kept in the insight. */
  onChange?: ((query: InsightQuery) => void) | undefined
  results: unknown
  title: string
  series: HiddenSeries
  onPick?: ((actors: Actors) => void) | undefined
}

/** Every number of trends or stickiness, with boxes for what the chart shows. */
export function ResultsTable({ query, onChange, results, title, series, onPick }: ResultsTableProps) {
  const own = useOwnColors()
  const hasOwnTheme = own !== undefined
  const list = useMemo(() => withLooks(query, results as Result[], hasOwnTheme), [query, results, hasOwnTheme])
  const isStickiness = query.kind === 'StickinessQuery'
  const display = displayOf(query)
  const isWhole = !isStickiness && isTotal(display)
  const isMap = !isStickiness && display === 'WorldMap'
  const [localSum, setLocalSum] = useState<Sum | null>(null)
  const stored = SUMS.find(({ value }) => value === query.trendsFilter?.detailedResultsAggregationType)?.value ?? 'total'
  const sum = (onChange ? null : localSum) ?? stored
  const [order, setOrder] = useState<string | undefined>()
  const [pinned, setPinned] = useState<string[]>([])
  const [most, setMost] = useState(COLUMNS)
  const format = isStickiness ? undefined : formatOf(query)

  const rows = list.map((result, index): Row => ({ index, result, key: `${index}` }))
  const names = useMemo(() => seriesNames(list), [list])
  const place = useMemo(() => slots(list), [list])
  const chosen = customizationsOf(query, list)
  const keys = [...new Set(list.map(seriesKey))]
  const parts = isStickiness ? [] : breakdownsOf(query.breakdownFilter ?? {})
  const isBroken = parts.length > 0 || list.some(({ breakdown_value }) => breakdown_value !== undefined && breakdown_value !== null)
  // One event with one breakdown: its name in every row would say nothing.
  const isMerged = isBroken && names.queries.size === 1 && parts.length < 2
  const icons = breakdownIcons(isStickiness ? null : query.breakdownFilter)
  const isCompared = list.some(({ compare_label }) => compare_label === 'previous')
  const hasBoxes = !isMap && keys.length > 1
  const hidden = new Set(series.hidden)
  const toggle = (key: string, isShown: boolean) => series.onHiddenChange(isShown ? series.hidden.filter((other) => other !== key) : [...series.hidden, key])

  const valueOfPart = ({ result }: Row, part: number) => {
    const value = result.breakdown_value
    return Array.isArray(value) ? (value[part] ?? null) : value
  }
  const partText = (row: Row, part: number) => {
    const { look } = row.result
    if (look?.label) return look.label
    // Of a cohort the value is an id, and only the label has its name.
    return parts.length < 2 ? (isMerged ? names.labels[row.index]! : splitName(row)) : breakdownLabel(valueOfPart(row, part) ?? null)
  }
  const splitName = (row: Row) => names.labels[row.index]!.split(' · ').slice(1).join(' · ') || breakdownLabel(row.result.breakdown_value)
  const seriesOf = ({ result }: Row) => names.queries.get(String(result.order ?? result.label)) ?? result.label
  const firstText = (row: Row) => (isMerged ? partText(row, 0) : isBroken ? seriesOf(row) : names.labels[row.index]!)
  const write = (value: number | null) => formatValue(value, format)

  const pick = (row: Row, index: number | null) => {
    if (!onPick) return
    const { result } = row
    const days = (result.days as (string | number)[])[index ?? 0]
    const actors = isStickiness
      ? stickinessActors(query, { result: result as StickinessResult, resultIndex: row.index, days: Number(days), value: result.data[index ?? 0] ?? 0 })
      : trendActors(query, { result: result as TrendResult, resultIndex: row.index, index, day: index === null ? null : String(days), value: null })
    if (actors) onPick(actors)
  }

  const canRename = onChange !== undefined && !isStickiness && formulasOf(query.trendsFilter ?? {}).length === 0
  const rename = (at: number, custom_name: string) => {
    const next = (query.series ?? []).map((node, index) => (index === at ? without({ ...node, custom_name: custom_name.trim() || undefined }) : node))
    onChange?.({ ...query, series: next } as InsightQuery)
  }

  const columns: DetailColumn<Row>[] = [
    {
      id: 'label',
      name: isMerged && parts[0] ? propertyLabel(String(parts[0].property), parts[0].type) : 'Series',
      head: (
        <span className="flex items-center gap-2">
          {hasBoxes && (
            <PickBox
              label="Show all series"
              checked={hidden.size === 0}
              some={hidden.size < keys.length}
              onChange={() => series.onHiddenChange(hidden.size === 0 ? keys : [])}
            />
          )}
          {isMerged && parts[0] ? propertyLabel(String(parts[0].property), parts[0].type) : 'Series'}
        </span>
      ),
      value: firstText,
      cell: (row) => {
        const key = seriesKey(row.result)
        const name = firstText(row)
        const at = row.result.order ?? 0
        return (
          <span className="flex items-center gap-2">
            {hasBoxes && <PickBox label={`Show ${names.labels[row.index]!}`} checked={!hidden.has(key)} onChange={(isShown) => toggle(key, isShown)} />}
            <span className="line-clamp-4 min-w-28 wrap-anywhere" title={name}>
              {isMerged && icons?.(row.result.breakdown_value)}
              {name}
            </span>
            {isCompared && <Badge>{row.result.compare_label === 'previous' ? 'Previous' : 'Current'}</Badge>}
            {canRename && !isMerged && <Rename name={name} onRename={(next) => rename(at, next)} />}
          </span>
        )
      },
    },
    ...(isBroken && !isMerged
      ? (parts.length > 0 ? parts : [undefined]).map((part, index): DetailColumn<Row> => ({
          id: `breakdown-${index}`,
          name: part ? propertyLabel(String(part.property), part.type) : 'Breakdown',
          canPin: true,
          value: (row) => {
            const value = valueOfPart(row, index)
            return typeof value === 'number' && parts.length > 1 ? value : partText(row, index)
          },
          text: (row) => partText(row, index),
          cell: (row) => (
            <span className="line-clamp-4 max-w-80 wrap-anywhere" title={partText(row, index)}>
              <WithIcon property={part?.property === undefined ? null : String(part.property)} value={valueOfPart(row, index)}>
                {partText(row, index)}
              </WithIcon>
            </span>
          ),
        }))
      : []),
    ...(onChange && !isMap
      ? [
          {
            id: 'color',
            name: 'Colour',
            cell: (row: Row) => {
              const { color, customColor } = chosen[row.index]!
              const usual = keys.indexOf(seriesKey(row.result))
              return (
                <ColorMenu
                  name={names.labels[row.index]!}
                  slot={slotOf(color, hasOwnTheme) ?? usual}
                  color={colorLook(customColor).color}
                  usual={usual}
                  onPick={(next) => onChange(customize(query, list, row.index, { color: next, customColor: undefined }))}
                />
              )
            },
          },
        ]
      : []),
    ...(isStickiness
      ? []
      : [
          {
            id: 'count',
            name: SUMS.find(({ value }) => value === sum)!.label,
            align: 'right' as const,
            ...(!isWhole && {
              head: (
                <Menu
                  align="end"
                  trigger={
                    <button type="button" className="inline-flex items-center gap-0.5 rounded-sm hover:text-text">
                      {SUMS.find(({ value }) => value === sum)!.label}
                      <ChevronDown size={12} aria-hidden />
                    </button>
                  }
                >
                  <MenuChoice
                    label="Sum up as"
                    value={sum}
                    options={SUMS}
                    onChange={(next) => {
                      if (!onChange) return setLocalSum(next as Sum)
                      onChange({ ...query, trendsFilter: without({ ...query.trendsFilter, detailedResultsAggregationType: next === 'total' ? undefined : next }) })
                    }}
                  />
                </Menu>
              ),
            }),
            value: ({ result }: Row) => sumOf(result, sum, isWhole),
            cell: (row: Row) => {
              const text = write(sumOf(row.result, sum, isWhole))
              return (
                <NumberButton onClick={isWhole && onPick ? () => pick(row, null) : undefined} label={`${names.labels[row.index]!}: ${text}. Show the people`}>
                  {text}
                </NumberButton>
              )
            },
          },
        ]),
  ]
  const longest = isWhole ? 0 : Math.max(0, ...list.map(({ data }) => data.length))
  const from = Math.max(0, longest - most)
  const now = list.find(({ compare_label }) => compare_label !== 'previous') ?? list[0]
  const before = list.find(({ compare_label }) => compare_label === 'previous')
  for (let index = from; index < longest; index++) {
    const day = now?.days[index]
    const earlier = before?.days[index]
    const name = isStickiness ? `${capital(query.interval ?? 'day')} ${day ?? index + 1}` : day === undefined ? '–' : headOf(String(day), query.interval)
    columns.push({
      id: `data-${index}`,
      name,
      align: 'right',
      ...(!isStickiness &&
        earlier !== undefined && {
          head: (
            <span className="flex flex-col items-end">
              <span>{name}</span>
              <span className="font-normal">{headOf(String(earlier), query.interval)}</span>
            </span>
          ),
        }),
      value: ({ result }) => {
        const value = result.data[index] ?? null
        return isStickiness && value !== null ? (result.count ? value / result.count : 0) : value
      },
      cell: (row) => {
        const value = row.result.data[index] ?? null
        const text = isStickiness ? (value === null ? '–' : formatShare(row.result.count ? value / row.result.count : 0)) : write(value)
        return (
          <NumberButton onClick={onPick && value !== null ? () => pick(row, index) : undefined} label={`${names.labels[row.index]!}, ${name}: ${text}. Show the people`}>
            {text}
            {isStickiness && value !== null && <span className="block text-xs text-muted">({formatValue(value)})</span>}
          </NumberButton>
        )
      },
    })
  }
  return (
    <DetailsCard title={title} data={() => detailsData(rows, columns, order)}>
      <DetailsTable
        label={`Detailed results of ${title}`}
        columns={columns}
        rows={rows}
        rowKey={({ key }) => key}
        ribbon={isMap ? undefined : ({ index, result }) => result.look?.color ?? slotColor(place[index]!)}
        isFaded={({ result }) => hidden.has(seriesKey(result))}
        order={order}
        onOrder={setOrder}
        pinned={pinned}
        onPin={setPinned}
        more={
          from > 0 && (
            <button type="button" className="rounded-sm text-xs font-medium whitespace-nowrap text-accent hover:underline" onClick={() => setMost(most + COLUMNS)}>
              +{Math.min(from, COLUMNS)} columns
            </button>
          )
        }
      />
    </DetailsCard>
  )
}

const capital = (word: string) => word.charAt(0).toUpperCase() + word.slice(1)

function Rename({ name, onRename }: { name: string; onRename: (name: string) => void }) {
  const [open, setOpen] = useState(false)
  const [text, setText] = useState(name)
  return (
    <Popover
      label="Rename series"
      open={open}
      onOpenChange={(next) => {
        setOpen(next)
        if (next) setText(name)
        // Leaving keeps what was typed, as in the title of the page.
        else if (text !== name) onRename(text)
      }}
      trigger={<IconButton size="sm" label={`Rename ${name}`} icon={<Pencil size={12} aria-hidden />} />}
    >
      <form
        className="w-64 p-2"
        onSubmit={(event) => {
          event.preventDefault()
          setOpen(false)
          if (text !== name) onRename(text)
        }}
      >
        <Input aria-label="Name of the series" value={text} onValueChange={setText} />
      </form>
    </Popover>
  )
}
