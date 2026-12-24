import { newInsightLink } from '@/features/insights/links'

/** A new insight that compares people by what this flag gave them. */
export const insightOfFlag = (teamId: number, key: string): string =>
  newInsightLink(
    teamId,
    {
      kind: 'TrendsQuery',
      series: [{ kind: 'EventsNode', event: '$pageview', name: '$pageview', math: 'dau' }],
      breakdownFilter: { breakdown: `$feature/${key}`, breakdown_type: 'event' },
      dateRange: { date_from: '-30d' },
    },
    { name: `Users by ${key}` },
  )

/** A new survey for people with this flag. */
export const surveyOfFlag = (teamId: number, id: number, variant?: string): string =>
  `/project/${teamId}/surveys/new?flag=${id}${variant === undefined ? '' : `&variant=${encodeURIComponent(variant)}`}`
