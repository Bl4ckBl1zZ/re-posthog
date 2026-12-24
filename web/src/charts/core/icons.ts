import { createContext, type ReactNode } from 'react'

/** Gives the picture for a value of a breakdown, such as a flag. Legends of the charts inside show it. */
export const ChartIcons = createContext<((value: unknown) => ReactNode) | null>(null)
