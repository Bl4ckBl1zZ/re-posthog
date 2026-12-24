import type { Rows } from './chart-data'
import { Grid } from './grid'
import type { TableLook } from './looks'

/** The rows of a stored insight. */
export function SqlTable({ data, look, title, instead }: { data: Rows; look: TableLook; title: string; instead?: string | undefined }) {
  return (
    <>
      {instead !== undefined && <p className="mb-2 text-xs text-muted">PostHog draws this in another way ({instead}), which does not exist here. These are its rows.</p>}
      <Grid label={title} data={data} look={look} />
    </>
  )
}
