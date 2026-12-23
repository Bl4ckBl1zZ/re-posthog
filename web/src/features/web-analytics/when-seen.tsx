import type { ReactNode } from 'react'

import { useWasSeen } from '@/features/dashboards/tile'

/** Asks for the numbers of a tile only when someone scrolls to it: a page has many. */
export function WhenSeen({ children }: { children: ReactNode }) {
  const { ref, seen } = useWasSeen()
  return (
    <div ref={ref} className={seen ? undefined : 'min-h-96'}>
      {seen && children}
    </div>
  )
}
