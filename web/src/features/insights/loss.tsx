import { TriangleAlert } from 'lucide-react'
import type { ReactNode } from 'react'

import { Banner } from '@/components/banner'

/**
 * What the copy from PostHog lost of an insight, or `null`. An empty list says that something is lost
 * and not what. The insight is calculated without it, so each place that shows its numbers says so.
 */
export type ImportLoss = { path: string; message: string }[] | null | undefined

export const LOSS_TEXT = 'Part of this insight was lost in the move from PostHog, so its numbers can be wrong.'

/** For pages with room for the reasons. */
export function LossBanner({ loss, children }: { loss: ImportLoss; children?: ReactNode }) {
  if (!loss) return null
  return (
    <Banner tone="warning">
      {LOSS_TEXT}
      {loss.length > 0 && (
        <ul className="mt-1 list-disc pl-5 wrap-anywhere">
          {loss.map(({ path, message }) => (
            <li key={`${path} ${message}`}>
              {path !== '' && <code>{path}</code>} {message}
            </li>
          ))}
        </ul>
      )}
      {children}
    </Banner>
  )
}

/** For the last line of a tile. */
export function LossMark({ loss }: { loss: ImportLoss }) {
  if (!loss) return null
  return (
    <span className="flex min-w-0 items-center gap-1 text-warning" title={LOSS_TEXT}>
      <TriangleAlert size={12} className="shrink-0" aria-hidden />
      <span className="truncate" aria-hidden>
        Can be wrong
      </span>
      <span className="sr-only">{LOSS_TEXT}</span>
    </span>
  )
}
