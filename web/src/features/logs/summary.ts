import { describe } from './filter-list'
import { type LogsSearch, rangeOf, type TracesSearch } from './search'
import { describeRange } from './time-range'

type Filters = Pick<LogsSearch, 'from' | 'to' | 'q' | 'levels' | 'services' | 'filters' | 'session' | 'person'> & Pick<TracesSearch, 'errors'>

/** The filters of a search in words, for saved views and the recent ones. */
export function summarize(search: Filters, timeZone: string, withTime = true): string[] {
  const { q, levels, services, filters, session, person, errors } = search
  return [
    ...(withTime ? [describeRange(rangeOf(search), timeZone)] : []),
    ...(q ? [`“${q}”`] : []),
    ...(levels?.length ? [`Level ${levels.join(', ')}`] : []),
    ...(services?.length ? [`Service ${services.join(', ')}`] : []),
    ...(errors ? ['With errors'] : []),
    ...(filters ?? []).map(describe),
    ...(session ? [`Session ${session}`] : []),
    ...(person ? [`Person ${person}`] : []),
  ]
}
