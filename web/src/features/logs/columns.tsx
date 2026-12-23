import { useQuery } from '@tanstack/react-query'
import { Columns3 } from 'lucide-react'
import { useState } from 'react'

import { saveCsv } from '@/charts/core/save-rows'
import { useCurrentProject } from '@/app/session'
import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Popover } from '@/components/popover'
import type { DateRange } from '@/lib/date-range'
import { useSettled } from '@/lib/use-settled'

import { attributeNamesQuery, type Log, logsPage, type LogsFilter } from './api'

const SOURCES = ['attributes', 'resource_attributes'] as const

/** The value of `attributes.<name>` or `resource_attributes.<name>`. */
export const valueOf = (log: Log, column: string): string => {
  const source = SOURCES.find((name) => column.startsWith(`${name}.`))
  return source === undefined ? '' : (log[source][column.slice(source.length + 1)] ?? '')
}

export const isColumn = (column: string) => SOURCES.some((name) => column.startsWith(`${name}.`) && column.length > name.length + 1)

/** Chooses attributes that get a column of their own. */
export function ColumnPicker({
  dateRange,
  columns,
  onChange,
}: {
  dateRange: DateRange
  columns: string[]
  onChange: (columns: string[]) => void
}) {
  const { team } = useCurrentProject()
  const [open, setOpen] = useState(false)
  const [search, setSearch] = useState('')
  const settled = useSettled(search)
  const own = useQuery({ ...attributeNamesQuery(team.id, 'logs', 'log', dateRange, settled), enabled: open })
  const resource = useQuery({ ...attributeNamesQuery(team.id, 'logs', 'resource', dateRange, settled), enabled: open })
  const options = [
    ...(own.data?.results ?? []).map(({ name }) => ({ value: `attributes.${name}`, label: name, group: 'Log' })),
    ...(resource.data?.results ?? []).map(({ name }) => ({
      value: `resource_attributes.${name}`,
      label: name,
      group: 'Resource',
    })),
  ]
  return (
    <Popover
      label="Columns"
      open={open}
      onOpenChange={setOpen}
      align="end"
      trigger={<Button icon={<Columns3 size={14} aria-hidden />}>Columns</Button>}
    >
      <div className="w-72 p-3">
        <MultiCombobox
          aria-label="Attributes as columns"
          placeholder="Attributes as columns"
          options={options}
          values={columns}
          onChange={(values) => onChange(values.filter(isColumn))}
          onSearch={setSearch}
          loading={own.isFetching || resource.isFetching}
        />
      </div>
    </Popover>
  )
}

const MOST = 10_000
const PAGE = 2000

/** Saves the first logs of a filter. Returns whether there were more. */
export async function exportCsv(teamId: number, filter: LogsFilter, columns: string[]): Promise<boolean> {
  const rows: unknown[][] = []
  let after: string | null = null
  do {
    const page = await logsPage(teamId, filter, after, PAGE)
    for (const log of page.results) {
      rows.push([
        log.timestamp,
        log.severity_text,
        log.service_name,
        log.body,
        ...columns.map((column) => valueOf(log, column)),
        log.trace_id,
        log.span_id,
        log.attributes,
        log.resource_attributes,
      ])
    }
    after = page.nextCursor
  } while (after !== null && rows.length < MOST)
  const names = ['timestamp', 'level', 'service', 'message', ...columns, 'trace_id', 'span_id', 'attributes', 'resource_attributes']
  saveCsv('logs', names, rows)
  return after !== null
}
