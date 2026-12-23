import type { ReactNode } from 'react'

import { Banner } from '@/components/banner'
import { plural } from '@/lib/format'

import type { Block } from '../api'
import type { PlayerState } from './controller'

/** What is missing in a recording. */
export function Notices({ state, blocks, children }: { state: PlayerState; blocks: Block[]; children?: ReactNode }) {
  const missing = blocks.filter(({ is_missing }) => is_missing).length
  return (
    <div className="mb-3 flex flex-col gap-2 empty:hidden">
      {children}
      {missing > 0 && <Banner tone="warning">Some parts of this recording are lost and are left out.</Banner>}
      {state.damaged > 0 && (
        <Banner tone="warning">{plural(state.damaged, 'part')} of what was loaded could not be read and is left out.</Banner>
      )}
    </div>
  )
}
