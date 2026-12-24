import { useQuery } from '@tanstack/react-query'
import { useRouter } from '@tanstack/react-router'
import { useMemo } from 'react'

import { useTeamId } from '@/app/session'
import { toast } from '@/components/toast'
import { copyText } from '@/lib/clipboard'
import type { DateRange } from '@/lib/date-range'

import { type AttributeFilter, type Log, settingsQuery } from './api'
import { isSet, personOf, sessionOf } from './format'
import type { LogsSearch } from './search'
import { around } from './time-range'

export function copy(text: string, what: string) {
  copyText(text).then(
    () => toast.success(`Copied ${what}`),
    () => toast.error('Could not copy', 'Select the text and copy it by hand.'),
  )
}

/** Session and person of a log or span, by the names of the project and the usual ones. */
export function useIdentity(item: { attributes: Record<string, string>; resource_attributes: Record<string, string> } | null) {
  const { data } = useQuery(settingsQuery(useTeamId()))
  return useMemo(
    () => ({
      session: item && sessionOf(item, data?.session_id_attribute_keys),
      person: item && personOf(item, data?.distinct_id_attribute_keys),
    }),
    [item, data],
  )
}

/** The address of one log, which opens it wherever the list is. */
export function useLogLink() {
  const router = useRouter()
  const teamId = useTeamId()
  return (log: Log) => {
    const { href } = router.buildLocation({
      to: '/project/$teamId/logs',
      params: { teamId },
      search: { ...toSearch(around(log.timestamp, 30)), open: log.uuid, at: log.timestamp },
    })
    return new URL(href, window.location.origin).href
  }
}

export const toSearch = ({ date_from, date_to }: DateRange) => ({ from: date_from ?? undefined, to: date_to ?? undefined })

const is = (key: string, value: string): AttributeFilter => ({ key, type: 'log', operator: 'exact', value: [value] })

export interface LogContext {
  label: string
  search: LogsSearch
}

/** What else can be looked at from one log: each forgets the search and the levels, and keeps to a time around it. */
export function contextsOf(log: Log, session: string | null): LogContext[] {
  return [
    {
      label: 'View surrounding logs',
      search: { ...toSearch(around(log.timestamp, 1)), ...(log.service_name !== '' && { services: [log.service_name] }), open: log.uuid },
    },
    { label: 'View all logs at this time', search: { ...toSearch(around(log.timestamp, 1)), open: log.uuid } },
    ...(isSet(log.trace_id)
      ? [{ label: 'View trace logs', search: { ...toSearch(around(log.timestamp, 5)), filters: [is('trace_id', log.trace_id)], open: log.uuid } }]
      : []),
    ...(session ? [{ label: 'View session logs', search: { ...toSearch(around(log.timestamp, 30)), session, open: log.uuid } }] : []),
  ]
}

/** JSON over several lines. Null if the text is none. */
export function pretty(text: string): string | null {
  if (!/^\s*[[{]/.test(text)) return null
  try {
    return JSON.stringify(JSON.parse(text), null, 2)
  } catch {
    return null
  }
}
