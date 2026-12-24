import type { Box } from './api'
import type { Placed } from './layout'

/** Where a tile stands. `group` only if the change also put it in another group, or in none. */
export type Stand = Placed & { group?: string | null }

/** One change of the layout: where the tiles stood, and where they stand now. Only those that moved. */
export interface Step {
  before: Stand[]
  after: Stand[]
}

export interface Steps {
  /** The last one at the end. */
  done: Step[]
  undone: Step[]
}

export const NO_STEPS: Steps = { done: [], undone: [] }
const MOST = 50

/** After a new change there is nothing to do again. */
export const withStep = ({ done }: Steps, step: Step): Steps => ({ done: [...done, step].slice(-MOST), undone: [] })

const only = (places: Stand[], present: ReadonlySet<number>) => places.filter(({ id }) => present.has(id))

/** Takes back the last change of tiles that are still there. Gives the places to go to. */
export function undo({ done, undone }: Steps, present: ReadonlySet<number>): { steps: Steps; places: Stand[] } | null {
  for (let at = done.length - 1; at >= 0; at--) {
    const places = only(done[at]!.before, present)
    if (places.length > 0) return { steps: { done: done.slice(0, at), undone: [...undone, done[at]!] }, places }
  }
  return null
}

export function redo({ done, undone }: Steps, present: ReadonlySet<number>): { steps: Steps; places: Stand[] } | null {
  for (let at = undone.length - 1; at >= 0; at--) {
    const places = only(undone[at]!.after, present)
    if (places.length > 0) return { steps: { done: [...done, undone[at]!], undone: undone.slice(0, at) }, places }
  }
  return null
}

export const boxOf = ({ x, y, w, h }: Box): Box => ({ x, y, w, h })
