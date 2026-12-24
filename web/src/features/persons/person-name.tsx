import { queryOptions, useQuery } from '@tanstack/react-query'

import { projectPath, request } from '@/api/request'
import { environmentQuery } from '@/features/settings/api'

import { peopleKey, type Person } from './api'
import { nameOf } from './names'

/** What the server takes at once. */
const MOST = 200
type Names = ReadonlyMap<string, string>
interface Batch {
  ids: Set<string>
  names: Promise<Names>
}
const waiting = new Map<number, Batch>()

async function askNames(teamId: number, ids: string[]): Promise<Names> {
  const { results } = await request<{ results: Record<string, Person> }>('POST', projectPath(teamId, 'persons/batch_by_distinct_ids/'), {
    body: { distinct_ids: ids },
  })
  // Without an address or a name, the server gives one of the ids. Then the one of the event says more.
  const named = Object.entries(results).filter(([, { name, distinct_ids }]) => !distinct_ids.includes(name))
  return new Map(named.map(([id, { name }]) => [id, name]))
}

/** All that a page asks at the same moment goes in one request. */
function findName(teamId: number, id: string): Promise<string | null> {
  let batch = waiting.get(teamId)
  if (!batch || batch.ids.size >= MOST) {
    const ids = new Set<string>()
    const names = new Promise<void>((resolve) => setTimeout(resolve)).then(() => {
      if (waiting.get(teamId)?.ids === ids) waiting.delete(teamId)
      return askNames(teamId, [...ids])
    })
    batch = { ids, names }
    waiting.set(teamId, batch)
  }
  batch.ids.add(id)
  return batch.names.then((names) => names.get(id) ?? null)
}

const nameQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: [...peopleKey(teamId), 'name', id],
    queryFn: () => findName(teamId, id),
    staleTime: 60_000,
    // The id is there all the same.
    retry: false,
  })

/** The name of a person to show, or the ID as long as there is none. */
export function usePersonName(teamId: number, person: { distinctId: string; properties?: Record<string, unknown> } | undefined): { name: string; isId: boolean } {
  const { distinctId = '', properties } = person ?? {}
  const isKnown = properties !== undefined
  const asked = useQuery({ ...nameQuery(teamId, distinctId), enabled: distinctId !== '' && !isKnown })
  // Which properties are a name is a setting of the project.
  const keys = useQuery({ ...environmentQuery(teamId), enabled: isKnown }).data?.settings.person_display_name_properties
  const name = isKnown ? nameOf(properties, Array.isArray(keys) ? (keys as string[]) : undefined) : asked.data
  return name ? { name, isId: false } : { name: distinctId, isId: true }
}

/** Only the text: the address or name of whom an id belongs to, or the id. `person-card.tsx` has the one with a card. */
export function PersonName({ teamId, distinctId }: { teamId: number; distinctId: string }) {
  const { name, isId } = usePersonName(teamId, { distinctId })
  return isId ? (
    <span className="font-mono text-xs wrap-anywhere">{name}</span>
  ) : (
    <span className="wrap-break-word" title={distinctId}>
      {name}
    </span>
  )
}
