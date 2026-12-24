import type { ReactNode, RefObject } from 'react'

import { useShortcut } from '@/lib/shortcuts'

interface TableToolsProps {
  /** Range, event, search and filters, with the switch for test users and the like at the right. */
  filters: ReactNode
  filtersEnd?: ReactNode
  /** Reload and how much there is, with columns and export at the right. */
  tools: ReactNode
  toolsEnd: ReactNode
}

/** The two rows above every table of this kind, with a line between them. */
export function TableTools({ filters, filtersEnd, tools, toolsEnd }: TableToolsProps) {
  return (
    <div className="mb-3 flex flex-col gap-2">
      <div className="flex flex-wrap items-start gap-2">
        <div className="flex min-w-0 flex-1 basis-72 flex-wrap items-center gap-2">{filters}</div>
        {filtersEnd && <div className="flex min-h-8 flex-wrap items-center gap-2">{filtersEnd}</div>}
      </div>
      <div className="h-px bg-line" />
      <div className="flex flex-wrap items-center gap-2">
        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">{tools}</div>
        <div className="flex flex-wrap items-center gap-2">{toolsEnd}</div>
      </div>
    </div>
  )
}

/** The key for a new filter: opens the picker of the bar inside of `place`. */
export function useFilterKey(place: RefObject<HTMLElement | null>) {
  useShortcut('f', 'Add a filter', () => {
    const buttons = [...(place.current?.querySelectorAll('button') ?? [])]
    buttons.find((button) => button.textContent?.trim() === 'Filter')?.click()
  })
}
