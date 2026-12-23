import { Download, Maximize2 } from 'lucide-react'
import { type ReactNode, useMemo, useState } from 'react'

import type { QueryAnswer, QueryNode, QueryRun } from '@/api/query'
import { ChartCaution } from '@/charts'
import { saveCsv, saveJson } from '@/charts/core/save-rows'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { Menu, MenuItem } from '@/components/menu'
import { QueryView } from '@/components/query-view'
import { Select } from '@/components/select'
import { MultiCombobox } from '@/components/combobox'
import { SidePanel } from '@/components/side-panel'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { hasPersons, SaveAsCohort } from '@/features/cohorts/save-as-cohort'
import { plural } from '@/lib/format'

import { SqlCell } from './cell'
import { choose, isNumeric, type Rows, toLabel } from './chart-data'
import { type ChartSettings, type Display, DISPLAYS } from './node'
import { isOverTime, SqlChart } from './sql-chart'

type Row = readonly unknown[]

interface ResultsProps {
  run: QueryRun<Row[]>
  teamId: number
  /** What gave the result. */
  query: QueryNode | undefined
  title: string
  timezone: string
  display: Display
  chart: ChartSettings
  onDisplay: (display: Display) => void
  onChart: (chart: ChartSettings) => void
  /** A doubt about the numbers, for exports. */
  caution: string | null
}

const toRows = ({ columns, types, results }: QueryAnswer<Row[]>): Rows => ({
  columns: columns ?? [],
  types: types?.map(([, type]) => type) ?? [],
  rows: results,
})

/** Lists and objects as JSON, everything else as it is. */
const toCell = (value: unknown) => (typeof value === 'number' ? value : value === null ? null : toLabel(value))

const toObjects = (columns: readonly string[], rows: readonly Row[]) =>
  rows.map((row) => Object.fromEntries(columns.map((column, index) => [column, row[index]])))

/** The answer to a query as a table or chart, with what can be done with it. */
export function Results({ run, teamId, query, title, timezone, display, chart, onDisplay, onChart, caution }: ResultsProps) {
  const { data } = run
  return (
    <section aria-label="Results" className="min-w-0 rounded-lg border border-line bg-surface">
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-2">
        <span className="mr-auto text-muted tabular-nums">
          {data ? `${plural(data.results.length, 'row')}${data.hasMore ? ', there are more' : ''}` : 'Results'}
        </span>
        <div className="w-36">
          <Select aria-label="Show as" options={DISPLAYS} value={display} onChange={onDisplay} />
        </div>
        {data && query && data.results.length > 0 && hasPersons(data.columns ?? []) && (
          <SaveAsCohort teamId={teamId} name={title} query={query} />
        )}
        <Menu
          align="end"
          trigger={
            <Button icon={<Download size={14} aria-hidden />} disabled={!data}>
              Export
            </Button>
          }
        >
          <MenuItem onSelect={() => data && saveCsv(title, data.columns ?? [], data.results, caution)}>CSV</MenuItem>
          <MenuItem onSelect={() => data && saveJson(title, toObjects(data.columns ?? [], data.results))}>JSON</MenuItem>
        </Menu>
      </div>
      <QueryView run={run} idle={<EmptyState title="No result yet">Run the query to see its rows here.</EmptyState>}>
        {(answer) => (
          <>
            {answer.hasMore && (
              <div className="p-3">
                <Banner>
                  These are only the first {answer.results.length.toLocaleString('en')} rows, also in an export. Write a
                  larger <code>LIMIT</code> to get more, up to 50,000.
                </Banner>
              </div>
            )}
            {display === 'ActionsTable' ? (
              <ResultTable data={toRows(answer)} />
            ) : (
              <ChartCaution value={caution}>
                <ResultChart
                  data={toRows(answer)}
                  title={title}
                  timezone={timezone}
                  display={display}
                  chart={chart}
                  onChart={onChart}
                  computedAt={answer.last_refresh}
                />
              </ChartCaution>
            )}
          </>
        )}
      </QueryView>
    </section>
  )
}

interface NumberedRow {
  index: number
  row: Row
}

function ResultTable({ data: { columns, types, rows } }: { data: Rows }) {
  const [open, setOpen] = useState<number | null>(null)
  const numbered = useMemo(() => rows.map((row, index): NumberedRow => ({ index, row })), [rows])
  const shown = useMemo(
    (): Column<NumberedRow>[] => [
      {
        id: 'open',
        header: 'Open row',
        hideHeader: true,
        width: '3.5rem',
        cell: ({ index }) => (
          <IconButton
            size="sm"
            label={`Open row ${index + 1}`}
            icon={<Maximize2 size={12} aria-hidden />}
            onClick={() => setOpen(index)}
          />
        ),
      },
      ...columns.map((name, at): Column<NumberedRow> => ({
        // Two columns can have the same name.
        id: `${at}`,
        header: name,
        width: '12rem',
        align: isNumeric(types[at]) ? 'right' : 'left',
        cell: ({ row }) => <SqlCell value={row[at]} />,
        sortValue: ({ row }) => toCell(row[at]),
      })),
    ],
    [columns, types],
  )
  const row = open === null ? undefined : rows[open]
  return (
    <>
      <DataTable
        label="Rows"
        columns={shown}
        rows={numbered}
        rowKey={({ index }) => index}
        height={`min(${rows.length * 33 + 50}px, 60vh)`}
        selectedKey={open}
        empty={<EmptyState title="No rows">The query worked, and nothing fits its conditions.</EmptyState>}
      />
      <SidePanel open={row !== undefined} onClose={() => setOpen(null)} title={`Row ${(open ?? 0) + 1}`} contentKey={open ?? ''} size="lg">
        <dl className="flex flex-col gap-3">
          {columns.map((name, at) => (
            <div key={at}>
              <dt className="mb-1 flex gap-2 font-medium">
                <span className="wrap-anywhere">{name}</span> <span className="text-xs leading-5 text-muted">{types[at]}</span>
              </dt>
              <dd>
                <CodeBlock code={pretty(row?.[at])} label={`Value of ${name}`} />
              </dd>
            </div>
          ))}
        </dl>
      </SidePanel>
    </>
  )
}

/** Lists, objects and JSON text over several lines. */
function pretty(value: unknown): string {
  if (typeof value !== 'string') return JSON.stringify(value ?? null, null, 2)
  if (!/^\s*[[{]/.test(value)) return value
  try {
    // Large numbers would be rounded: leave a text that has any as it is.
    return /\d{16}/.test(value) ? value : JSON.stringify(JSON.parse(value), null, 2)
  } catch {
    return value
  }
}

interface ResultChartProps extends Pick<ResultsProps, 'title' | 'timezone' | 'chart' | 'onChart'> {
  display: Exclude<Display, 'ActionsTable'>
  data: Rows
  computedAt: string
}

const NONE = ''

function ResultChart({ data, title, timezone, display, chart, onChart, computedAt }: ResultChartProps) {
  const choice = useMemo(() => choose(data, chart), [data, chart])
  const { x, y, breakdown } = choice
  const options = [...new Set(data.columns)].map((name) => ({ value: name, label: name }))
  return (
    <div className="p-4">
      <div className="mb-4 flex flex-wrap items-end gap-3">
        {display !== 'BoldNumber' && (
          <Picker label="X axis">
            <Select aria-label="X axis" options={options} value={x ?? NONE} placeholder="Column" onChange={(next) => onChart({ ...chart, x: next })} />
          </Picker>
        )}
        <Picker label="Values" wide>
          <MultiCombobox aria-label="Values" options={options} values={y} onChange={(next) => onChart({ ...chart, y: next })} />
        </Picker>
        {display !== 'ActionsPie' && display !== 'BoldNumber' && isOverTime(data, choice) && (
          <Picker label="Split by">
            <Select
              aria-label="Split by"
              options={[{ value: NONE, label: 'Nothing' }, ...options.filter(({ value }) => value !== x && !y.includes(value))]}
              value={breakdown ?? NONE}
              onChange={(next) => onChart({ ...chart, breakdown: next === NONE ? null : next })}
            />
          </Picker>
        )}
      </div>
      <SqlChart data={data} choice={choice} display={display} title={title} timezone={timezone} computedAt={computedAt} />
    </div>
  )
}

function Picker({ label, wide = false, children }: { label: string; wide?: boolean; children: ReactNode }) {
  return (
    <div className={wide ? 'w-72 max-w-full' : 'w-44'}>
      <div aria-hidden className="mb-1 font-medium">
        {label}
      </div>
      {children}
    </div>
  )
}
