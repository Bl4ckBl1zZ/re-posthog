import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { CirclePlay } from 'lucide-react'
import { useState } from 'react'

import { type QueryNode, type QuerySpec, useQueryRun } from '@/api/query'
import { Download } from 'lucide-react'

import { Button } from '@/components/button'
import { QueryView } from '@/components/query-view'
import { SidePanel } from '@/components/side-panel'
import { EmptyState } from '@/components/states'
import { environmentQuery } from '@/features/settings/api'
import { SaveAsCohort } from '@/features/cohorts/save-as-cohort'
import { personsExportUrl } from '@/features/persons/api'
import { download } from '@/lib/download'
import { plural } from '@/lib/format'

import { type Actors, pathsAround } from './actors'

interface Actor {
  id: string
  distinct_ids?: string[]
  /** Missing for a person who was deleted or merged since. */
  properties?: Record<string, unknown>
  group_type_index?: number
}

const PAGE = 100
/** What the server takes for a project without a choice of its own, and for groups. */
const PERSON_NAMES = ['email', 'Email', 'name', 'Name', 'username', 'Username', 'UserName']

const word = (value: unknown) =>
  typeof value === 'number' ? String(value) : typeof value === 'string' && value.trim() !== '' ? value : undefined

/** What a person is called: mail address, name, or the id that the app gave. */
export function actorName({ id, distinct_ids, properties = {} }: Actor, names = PERSON_NAMES): string {
  return names.map((name) => word(properties[name])).find(Boolean) ?? distinct_ids?.[0] ?? id
}

interface PersonsPanelProps {
  teamId: number
  actors: Actors | null
  onClose: () => void
  /** Filters of the dashboard that the value was counted with. */
  overrides?: Omit<QuerySpec, 'query'> | undefined
}

/** The persons behind a value of a chart, at the side of the page. */
export function PersonsPanel({ teamId, actors, onClose, overrides }: PersonsPanelProps) {
  // Keeps its content while it slides away.
  const [last, setLast] = useState(actors)
  if (actors && actors !== last) setLast(actors)
  return (
    <SidePanel open={actors !== null} onClose={onClose} title={last?.title ?? 'Persons'} contentKey={JSON.stringify(last?.source)}>
      {last && <Persons teamId={teamId} source={last.source} title={last.title} overrides={overrides} />}
    </SidePanel>
  )
}

const isGroups = (rows: readonly [Actor, ...unknown[]][]) => rows[0]?.[0].group_type_index !== undefined

interface PersonsProps {
  teamId: number
  source: QueryNode
  title: string
  overrides: PersonsPanelProps['overrides']
}

function Persons({ teamId, source, title, overrides }: PersonsProps) {
  const own = useQuery(environmentQuery(teamId)).data?.settings.person_display_name_properties
  const [limit, setLimit] = useState(PAGE)
  const run = useQueryRun<[Actor, ...unknown[]][]>(teamId, {
    ...overrides,
    query: { kind: 'ActorsQuery', source, select: ['actor'], orderBy: [], limit },
  })
  return (
    <QueryView run={run}>
      {({ results, hasMore }) => {
        const names = !isGroups(results) && Array.isArray(own) && own.length > 0 ? (own as string[]) : PERSON_NAMES
        return results.length === 0 ? (
          <EmptyState title="Nobody">Nobody stands behind this value.</EmptyState>
        ) : (
          <div className="flex flex-col gap-3">
            <div className="flex items-center justify-between gap-2">
              <p className="text-muted">
                {hasMore ? `The first ${results.length}` : plural(results.length, isGroups(results) ? 'group' : 'person')}
              </p>
              {!isGroups(results) && (
                <div className="flex flex-wrap justify-end gap-2">
                  <Button
                    size="sm"
                    icon={<Download size={14} aria-hidden />}
                    onClick={() => download(personsExportUrl(teamId, { source, overrides: overrides?.filtersOverride }))}
                  >
                    Export CSV
                  </Button>
                  <SaveAsCohort teamId={teamId} name={title} filters={overrides?.filtersOverride} query={{ kind: 'ActorsQuery', source, select: ['actor'] }} />
                </div>
              )}
            </div>
            {/* A dashboard can change the funnel, and paths would not know. */}
            {overrides === undefined && pathsAround(source).length > 0 && (
              <nav aria-label="Paths of these people" className="flex flex-wrap gap-x-4 gap-y-1">
                {pathsAround(source).map(({ label, query }) => (
                  <Link key={label} to="/project/$teamId/insights/new" params={{ teamId }} search={{ q: query }} className="text-accent hover:underline">
                    {label}
                  </Link>
                ))}
              </nav>
            )}
            <ul className="flex flex-col divide-y divide-line">
              {results.map(([actor]) => (
                <li key={actor.id} className="relative flex flex-col py-2 pr-24">
                  {actor.group_type_index === undefined && actor.properties ? (
                    <Link
                      to="/project/$teamId/persons/$personId"
                      params={{ teamId, personId: actor.id }}
                      className="wrap-anywhere text-accent hover:underline"
                    >
                      {actorName(actor, names)}
                    </Link>
                  ) : (
                    <span className="wrap-anywhere">{actorName(actor, names)}</span>
                  )}
                  {actor.distinct_ids?.[0] !== undefined && actorName(actor, names) !== actor.distinct_ids[0] && (
                    <span className="font-mono text-xs wrap-anywhere text-muted">{actor.distinct_ids[0]}</span>
                  )}
                  {actor.group_type_index === undefined && actor.properties && (
                    <Link
                      to="/project/$teamId/persons/$personId"
                      params={{ teamId, personId: actor.id }}
                      search={{ tab: 'recordings' }}
                      aria-label={`Recordings of ${actorName(actor, names)}`}
                      className="absolute top-2 right-0 inline-flex items-center gap-1 text-xs text-muted hover:text-text hover:underline"
                    >
                      <CirclePlay size={13} aria-hidden />
                      Recordings
                    </Link>
                  )}
                </li>
              ))}
            </ul>
            {hasMore && (
              <div>
                <Button size="sm" onClick={() => setLimit(limit + PAGE)} loading={run.isRunning}>
                  Load more
                </Button>
              </div>
            )}
          </div>
        )
      }}
    </QueryView>
  )
}
