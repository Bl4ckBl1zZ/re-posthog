import { Info } from 'lucide-react'

import { ButtonAnchor } from '@/components/button'
import type { MemberNotice } from '@/features/auth/api'

/** The message of the organisation above a page. The frame of the app shows it to every member. */
export function MemberNoticeBar({ notice }: { notice: MemberNotice }) {
  const { message, action } = notice
  // The server takes no other address. This is only to be sure.
  const isSafe = action !== null && /^https?:\/\//.test(action.url)
  return (
    <aside aria-label="Notice of the organisation" className="flex flex-wrap items-center gap-3 rounded-md border border-line bg-accent-soft px-3 py-2">
      <Info size={16} className="shrink-0 text-accent" aria-hidden />
      <p className="min-w-0 flex-1 whitespace-pre-line wrap-anywhere">{message}</p>
      {isSafe && (
        <ButtonAnchor size="sm" href={action.url} target="_blank" rel="noreferrer">
          {action.label}
        </ButtonAnchor>
      )}
    </aside>
  )
}
