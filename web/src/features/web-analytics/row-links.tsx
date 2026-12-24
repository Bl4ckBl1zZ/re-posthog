import { Link, linkOptions } from '@tanstack/react-router'
import { CirclePlay, TriangleAlert } from 'lucide-react'

import { useTeamId } from '@/app/session'
import type { PropertyFilter } from '@/components/property-filter'
import { Tooltip } from '@/components/tooltip'

import { conditionsOf } from './api'
import type { WebSearch } from './search'
import type { Drill } from './toggle'

const NONE: Drill = { filters: [] }

/** The dates and conditions of the page, and those of a row if there is one. */
export function conditions(search: WebSearch, { around = [], filters }: Drill): PropertyFilter[] {
  const row = [...around, ...filters]
  // A row is one of the values that the page is filtered by, so it says more than the page.
  const page = conditionsOf(search).filter((one) => !row.some(({ type, key, operator }) => one.type === type && one.key === key && one.operator === operator))
  return [...page, ...row]
}

/** Recordings of the same people. Also short ones: a visit of a second counts here too. */
export const recordingsLink = (teamId: number, search: WebSearch, row: Drill = NONE) =>
  linkOptions({
    to: '/project/$teamId/replay',
    params: { teamId },
    search: { from: search.from ?? '-7d', to: search.to, properties: conditions(search, row), withoutTests: search.external ?? false, min: 0 },
  })

export const errorsLink = (teamId: number, search: WebSearch, row: Drill = NONE) =>
  linkOptions({
    to: '/project/$teamId/error_tracking',
    params: { teamId },
    search: { date_from: search.from ?? '-7d', date_to: search.to, filters: conditions(search, row), external: search.external ?? false },
  })

const LOOK = 'inline-flex h-7 items-center gap-1.5 rounded-md px-1.5 text-xs text-muted hover:bg-sunken hover:text-text'

/** From a row to the recordings of the same people, and for pages to their errors. */
export function RowLinks({ search, row, name, withErrors }: { search: WebSearch; row: Drill; name: string; withErrors: boolean }) {
  const teamId = useTeamId()
  return (
    <span className="inline-flex justify-end">
      <Tooltip content="View recordings of these visitors">
        <Link {...recordingsLink(teamId, search, row)} aria-label={`View recordings: ${name}`} className={LOOK}>
          <CirclePlay size={14} aria-hidden />
          <span className="hidden @min-[44rem]:inline">View recordings</span>
        </Link>
      </Tooltip>
      {withErrors && (
        <Tooltip content="View errors of this page">
          <Link {...errorsLink(teamId, search, row)} aria-label={`View errors: ${name}`} className={LOOK}>
            <TriangleAlert size={14} aria-hidden />
          </Link>
        </Tooltip>
      )}
    </span>
  )
}
