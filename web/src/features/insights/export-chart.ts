import type { RefObject } from 'react'

import type { QueryAnswer } from '@/api/query'
import { type ChartExports, saveBlob, saveCsv, saveTable, saveXlsx } from '@/charts'
import { toast } from '@/components/toast'

import { LOSS_TEXT } from './loss'

export type ExportFormat = 'png' | 'csv' | 'xlsx'

export interface ChartFiles {
  save: (format: ExportFormat) => void
  copyImage: () => void
}

interface FilesOf {
  chart: RefObject<ChartExports | null>
  /** For results that are drawn without a chart, such as the rows of SQL. */
  answer: Pick<QueryAnswer, 'columns' | 'results'> | undefined
  title: string
  isLossy: boolean
}

const failed = (error: unknown) => void toast.error('The picture could not be made', error instanceof Error ? error.message : undefined)

/** Files of what is drawn now. They are made in the browser, so they are there at once. */
export function filesOf({ chart, answer, title, isLossy }: FilesOf): ChartFiles {
  const noChart = () => void toast.error('There is no chart to export', 'Wait until it is calculated.')
  return {
    save: (format) => {
      const now = chart.current
      const caution = isLossy ? LOSS_TEXT : null
      if (format === 'png') {
        if (!now) return noChart()
        return void now.png().then((blob) => saveBlob(blob, title, 'png'), failed)
      }
      if (now) return saveTable(format, title, now.table(), caution)
      if (!answer?.columns || !Array.isArray(answer.results)) return noChart()
      const rows = (answer.results as unknown[]).map((row): unknown[] => (Array.isArray(row) ? row : [row]))
      ;(format === 'csv' ? saveCsv : saveXlsx)(title, answer.columns, rows, caution)
    },
    copyImage: () => {
      const now = chart.current
      if (!now) return noChart()
      if (typeof ClipboardItem === 'undefined') return void toast.error('This browser cannot copy pictures')
      // Safari wants the promise itself, while the click still counts.
      navigator.clipboard.write([new ClipboardItem({ 'image/png': now.png() })]).then(() => toast.success('Image copied'), failed)
    },
  }
}
