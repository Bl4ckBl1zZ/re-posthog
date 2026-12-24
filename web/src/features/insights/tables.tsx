import { FunnelTable, FunnelTrendTable, BoxTable, TimeTable } from './funnel-table'
import { displayOf } from './query'
import { hasResultsTable, ResultsTable, type ResultsTableProps } from './results-table'
import { WithTheme } from './themes'

/** The table below the chart, with every number of it. Nothing for kinds whose chart is a table already. */
export function DetailedResults(props: ResultsTableProps) {
  const { query, results } = props
  if (results === null || results === undefined || (Array.isArray(results) && results.length === 0)) return null
  return <WithTheme id={query.dataColorTheme}>{tableOf(props)}</WithTheme>
}

function tableOf(props: ResultsTableProps) {
  const { query } = props
  if (hasResultsTable(query)) return <ResultsTable {...props} />
  if (query.kind === 'TrendsQuery' && displayOf(query) === 'BoxPlot') return <BoxTable {...props} />
  if (query.kind !== 'FunnelsQuery') return null
  const view = query.funnelsFilter?.funnelVizType ?? 'steps'
  if (view === 'steps') return <FunnelTable {...props} />
  return view === 'trends' ? <FunnelTrendTable {...props} /> : <TimeTable {...props} />
}
