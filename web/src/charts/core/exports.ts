import { createContext, type RefObject } from 'react'
import type { TableData } from './csv'

/** What a chart can give to a menu that is outside of it. */
export interface ChartExports {
  png: () => Promise<Blob>
  table: () => TableData
}

/** Where the chart below puts it. `null` while there is nothing to export. */
export const ChartExportsSlot = createContext<RefObject<ChartExports | null> | null>(null)
