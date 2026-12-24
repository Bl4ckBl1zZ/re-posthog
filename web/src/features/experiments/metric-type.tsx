import { Badge } from '@/components/badge'
import { Tooltip } from '@/components/tooltip'

import type { AnyMetric } from './api'
import { isOld, METRIC_TYPES } from './metric'

export const typeName = (metric: AnyMetric) =>
  isOld(metric) ? 'Legacy' : (METRIC_TYPES.find(({ value }) => value === metric.metric_type)?.label ?? metric.metric_type)

/** Of which type it is, or that nothing calculates it any more. */
export function MetricTypeBadge({ metric }: { metric: AnyMetric }) {
  if (!isOld(metric)) return <Badge>{typeName(metric)}</Badge>
  return (
    <Tooltip content="From an older version of PostHog. It cannot be calculated here, so replace it.">
      <span tabIndex={0} className="inline-flex rounded-sm">
        <Badge tone="warning">Legacy</Badge>
      </span>
    </Tooltip>
  )
}
