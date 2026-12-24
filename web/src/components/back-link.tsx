import { Link, type LinkProps } from '@tanstack/react-router'
import { ArrowLeft } from 'lucide-react'
import type { ReactNode } from 'react'

import { useTeamId } from '@/app/session'
import { rememberedSearch } from '@/lib/list-memory'

interface BackLinkProps {
  /** The page of the list, such as `/project/$teamId/insights`. */
  to: string
  /** The `key` that the list gives to `useListMemory`. */
  memoryKey: string
  children: ReactNode
}

/** Leads back to a list, with the search, filters and order that it had. */
export function BackLink({ to, memoryKey, children }: BackLinkProps) {
  const teamId = useTeamId()
  // The list checks what it gets, as with any address.
  const link = { to, params: { teamId }, search: rememberedSearch(teamId, memoryKey) ?? {} } as unknown as LinkProps
  return (
    <Link {...link} className="inline-flex items-center gap-1 rounded-sm text-muted hover:text-text">
      <ArrowLeft size={14} aria-hidden />
      {children}
    </Link>
  )
}
