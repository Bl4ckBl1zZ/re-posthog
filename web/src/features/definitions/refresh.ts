import type { QueryClient } from '@tanstack/react-query'

import { definitionsKey, type Kind } from './api'

/** After a change. The pickers of the whole app show these too. */
export const refreshDefinitions = (client: QueryClient, teamId: number, kind: Kind) =>
  Promise.all([
    client.invalidateQueries({ queryKey: definitionsKey(teamId, kind) }),
    client.invalidateQueries({ queryKey: [kind === 'event_definitions' ? 'choices' : 'property-definitions', teamId] }),
  ])
