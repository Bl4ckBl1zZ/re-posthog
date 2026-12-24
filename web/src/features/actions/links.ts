import { newInsightLink } from '@/features/insights/links'

import type { Action } from './api'

type Named = Pick<Action, 'id' | 'name'>

/** A trend of the action, to try it out. */
export const insightOf = (teamId: number, { id, name }: Named) =>
  newInsightLink(teamId, { kind: 'TrendsQuery', series: [{ kind: 'ActionsNode', id, name, math: 'total' }] })

/** For the list of recordings: those in which it happened. */
export const recordingsOf = ({ id, name }: Named) => ({ event_filters: [{ action: id, name }] })
