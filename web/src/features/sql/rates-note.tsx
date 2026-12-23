import { useQuery } from '@tanstack/react-query'

import { schemaQuery } from './api'

const CONVERTS = /convertCurrency|"math_property_revenue_currency":(?!null)/i

/** Up to which day there are exchange rates, for a query that converts currencies. */
export function RatesNote({ teamId, query }: { teamId: number; query: unknown }) {
  const isShown = CONVERTS.test(JSON.stringify(query) ?? '')
  const { data } = useQuery({ ...schemaQuery(teamId), select: (schema) => schema.exchange_rates_until, enabled: isShown })
  if (!isShown || !data) return null
  return (
    <p className="text-sm text-muted">
      Exchange rates up to {data}, from the European Central Bank and the U.S. Treasury. Later days have the rates of that day.
    </p>
  )
}
