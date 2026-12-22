import { useState } from 'react'
import type { TableData } from '../core/csv'

const ROWS = 100
const COLUMNS = 50

/** The numbers behind a chart. Large tables are cut; the CSV has everything. */
export function DataTable({ data, label }: { data: TableData; label: string }) {
  const [rows, setRows] = useState(ROWS)
  const columns = data.columns.slice(0, COLUMNS)
  const moreColumns = data.columns.length - columns.length
  return (
    <>
      <table className="chart-table" aria-label={label}>
        <thead>
          <tr>
            {columns.map((column, index) => (
              <th key={index} scope="col" title={column}>
                <span className="chart-clip">{column}</span>
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {data.rows.slice(0, rows).map(([heading, ...cells], index) => (
            <tr key={index}>
              <th scope="row" title={heading?.text}>
                <span className="chart-clip">{heading?.text}</span>
              </th>
              {cells.slice(0, COLUMNS - 1).map((cell, column) => (
                <td key={column}>{cell.text}</td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
      {data.rows.length > rows && (
        <button type="button" onClick={() => setRows(rows + ROWS)}>
          Show more ({data.rows.length - rows} rows left)
        </button>
      )}
      {moreColumns > 0 && <p className="chart-notes">{moreColumns} more columns are in the CSV.</p>}
    </>
  )
}
