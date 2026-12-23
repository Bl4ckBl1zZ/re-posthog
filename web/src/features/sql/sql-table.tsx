import { useMemo } from 'react'

import { formatValue } from '@/charts'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'

import { SqlCell } from './cell'
import { isNumeric, type Rows, toLabel } from './chart-data'
import { cellColors, formatCell, records, type Rule, settingsOf, type TableLook } from './looks'

export interface NumberedRow {
  index: number
  row: readonly unknown[]
}

/** Lists and objects as JSON, everything else as it is. */
const toCell = (value: unknown) => (typeof value === 'number' ? value : value === null ? null : toLabel(value))

/** The columns of a result, with the names, formats and colours that somebody chose. */
export function useSqlColumns({ columns, types }: Rows, look: TableLook, width?: string): Column<NumberedRow>[] {
  return useMemo(() => {
    const rules = records<Rule>(look.conditionalFormatting)
    return columns.map((name, at): Column<NumberedRow> => {
      const settings = settingsOf(look, name)
      const label = settings?.display?.label
      const isColored = rules.some(({ columnName }) => columnName === name)
      return {
        // Two columns can have the same name.
        id: `${at}`,
        header: typeof label === 'string' && label !== '' ? label : name,
        ...(width !== undefined && { width }),
        align: isNumeric(types[at]) ? 'right' : 'left',
        cell: ({ row }) => {
          const text = formatCell(row[at], settings?.formatting, formatValue)
          return text === null ? <SqlCell value={row[at]} /> : <span>{text}</span>
        },
        ...(isColored && { cellStyle: ({ row }) => cellColors(rules, name, row[at], types[at] ?? '') }),
        sortValue: ({ row }) => toCell(row[at]),
      }
    })
  }, [columns, types, look, width])
}

/** The rows of a stored insight. */
export function SqlTable({ data, look, title, instead }: { data: Rows; look: TableLook; title: string; instead?: string | undefined }) {
  const columns = useSqlColumns(data, look)
  const rows = useMemo(() => data.rows.map((row, index): NumberedRow => ({ index, row })), [data.rows])
  return (
    <>
      {instead !== undefined && (
        <p className="mb-2 text-xs text-muted">PostHog draws this as {instead}, which does not exist here for SQL. These are its rows.</p>
      )}
      <DataTable label={title} columns={columns} rows={rows} rowKey={({ index }) => index} empty={<EmptyState title="No rows" />} />
    </>
  )
}
