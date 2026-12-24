import type { Column, Sort } from '@/components/table'

const collator = new Intl.Collator('en', { numeric: true, sensitivity: 'base' })

/**
 * Rows in the order of a column, for tables whose order is in the address: they show the rows as they come. What has no
 * value stands at the end, whichever way it is sorted.
 */
export function sortedBy<Row>(rows: readonly Row[] | undefined, columns: readonly Column<Row>[], { column, descending }: Sort): Row[] | undefined {
  const valueOf = columns.find(({ id }) => id === column)?.sortValue
  if (!rows || !valueOf) return rows && [...rows]
  const direction = descending ? -1 : 1
  return rows.toSorted((left, right) => {
    const [a, b] = [valueOf(left), valueOf(right)]
    if (a === null || a === undefined) return b === null || b === undefined ? 0 : 1
    if (b === null || b === undefined) return -1
    return direction * (typeof a === 'number' && typeof b === 'number' ? a - b : collator.compare(String(a), String(b)))
  })
}
