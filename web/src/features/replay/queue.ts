import type { Recording } from './api'

export type Direction = 'older' | 'newer'

/**
 * What plays after a recording: the row below in the list for older ones, the one above for newer
 * ones, however the list is sorted.
 */
export function nextOf<Row extends Pick<Recording, 'id'>>(
  rows: readonly Row[],
  current: string | undefined,
  direction: Direction,
): Row | undefined {
  const index = rows.findIndex(({ id }) => id === current)
  if (index < 0) return current === undefined ? rows[0] : undefined
  return rows[direction === 'older' ? index + 1 : index - 1]
}
