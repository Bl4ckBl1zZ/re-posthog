import '../charts.css'
import { use, useEffect, useRef, useState, type ReactNode } from 'react'
import { ChartCaution } from '../core/caution'
import type { TableData } from '../core/csv'
import { ChartExportsSlot } from '../core/exports'
import { useSeen, useWidth } from '../core/hooks'
import { download, toPng } from '../core/png'
import { saveTable } from '../core/save-rows'
import type { ChartProps } from '../types'
import { DataTable } from './DataTable'

export const DEFAULT_HEIGHT = 300

interface FrameProps {
  chart: ChartProps
  table: () => TableData
  legend?: ReactNode
  /** Shown below the drawing, such as what a dotted line means. */
  notes?: (string | false | null | undefined)[]
  /** Whose data it is, also below the table. */
  credit?: ReactNode
  empty?: boolean
  /** The drawing already is a table, so there is nothing to switch to. */
  isTable?: boolean
  /** It can be wider than a phone, so the keyboard must be able to scroll it. */
  scrolls?: boolean
  children: (width: number, height: number) => ReactNode
}

/** Everything around a drawing: legend, table view, export, and waiting until it is on screen. */
export function Frame({ chart, table, legend, notes = [], credit, empty = false, isTable = false, scrolls = false, children }: FrameProps) {
  const { title, height = DEFAULT_HEIGHT, loading = false, toolbar = true, legendPosition = 'top' } = chart
  const root = useRef<HTMLElement>(null)
  const body = useRef<HTMLDivElement>(null)
  const seen = useSeen(root)
  const width = useWidth(body)
  const [asTable, setAsTable] = useState(false)
  const [failed, setFailed] = useState(false)
  const caution = use(ChartCaution)
  const slot = use(ChartExportsSlot)
  // After every drawing, since the table is that of what is drawn now.
  useEffect(() => {
    if (!slot || empty) return
    const own = { png: () => (root.current ? toPng(root.current, title) : Promise.reject(new Error('There is no chart'))), table }
    slot.current = own
    return () => {
      if (slot.current === own) slot.current = null
    }
  })
  const isBeside = legendPosition === 'left' || legendPosition === 'right'
  const aside = legendPosition !== 'top' && !asTable && legend
  const texts = notes.filter((note) => typeof note === 'string')
  const exportPng = () => {
    if (!root.current) return
    setFailed(false)
    toPng(root.current, title).then(
      (blob) => download(blob, title, 'png'),
      () => setFailed(true),
    )
  }
  return (
    <figure className="chart" ref={root} aria-label={title} aria-busy={loading}>
      {(toolbar || (legend && legendPosition === 'top')) && (
        <div className="chart-head">
          {!asTable && legendPosition === 'top' && legend}
          {toolbar && !empty && (
            <div className="chart-tools" data-no-export>
              {!isTable && (
                <button type="button" aria-pressed={asTable} onClick={() => setAsTable(!asTable)}>
                  Table
                </button>
              )}
              <button
                type="button"
                aria-label="Download as CSV"
                onClick={() => saveTable('csv', title, table(), caution)}
              >
                CSV
              </button>
              <button type="button" aria-label="Download for Excel" onClick={() => saveTable('xlsx', title, table(), caution)}>
                XLSX
              </button>
              <button type="button" aria-label="Download as PNG" onClick={exportPng}>
                PNG
              </button>
            </div>
          )}
        </div>
      )}
      <div className="chart-middle" data-legend={aside ? legendPosition : undefined}>
        <div
          className="chart-body"
          ref={body}
          style={{ height }}
          data-loading={loading}
          {...(scrolls && !empty && { tabIndex: 0, role: 'group', 'aria-label': title })}
        >
          {empty ? (
            <div className="chart-empty">{loading ? 'Loading…' : 'No data for this period'}</div>
          ) : !seen || width === 0 ? null : asTable ? (
            <DataTable data={table()} label={title} />
          ) : (
            children(width, height)
          )}
        </div>
        {aside && (
          <div className="chart-aside" style={isBeside ? { maxHeight: height } : undefined}>
            {aside}
          </div>
        )}
      </div>
      {!empty && !asTable && texts.length > 0 && <p className="chart-notes">{texts.join(' · ')}</p>}
      {!empty && credit && <p className="chart-notes">{credit}</p>}
      {!empty && caution !== null && <p className="chart-notes">{caution}</p>}
      {failed && (
        <p className="chart-notes" role="alert" data-no-export>
          The image could not be made.
        </p>
      )}
    </figure>
  )
}
