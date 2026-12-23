import { createContext } from 'react'

/** A doubt about all numbers of the charts inside. It is written below them, and in their CSV and PNG. */
export const ChartCaution = createContext<string | null>(null)
