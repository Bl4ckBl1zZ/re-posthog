import { useMemo, useState } from 'react'
import { bucketOf, bucketTitle, incompleteFrom, parseBuckets, timeTicks } from '../core/time'
import type { Annotation, Interval, TimeProps } from '../types'
import type { SeriesAxis, SeriesMark } from './SeriesChart'

interface TimeAxis {
  axis: SeriesAxis
  marks: SeriesMark[]
}

const NO_NOTES: readonly Annotation[] = []

export function useTimeAxis(
  days: readonly string[],
  previousDays: readonly string[] | undefined,
  interval: Interval,
  { timezone, weekStart, computedAt }: TimeProps,
  locale: string | undefined,
  annotations: readonly Annotation[] = NO_NOTES,
): TimeAxis {
  const [mounted] = useState(Date.now)
  const now = computedAt === undefined ? mounted : Date.parse(computedAt)
  // Results are often rebuilt with the same periods; the text decides if anything changed.
  const text = JSON.stringify([days, previousDays ?? null])
  return useMemo(() => {
    const [own, before] = JSON.parse(text) as [string[], string[] | null]
    const buckets = parseBuckets(own, timezone)
    const previous = before && parseBuckets(before, timezone)
    const title = (index: number, isPrevious: boolean) => {
      const bucket = (isPrevious && previous ? previous : buckets)[index]
      return bucket ? bucketTitle(bucket, interval, timezone, weekStart, locale) : '–'
    }
    return {
      axis: {
        count: buckets.length,
        name: 'Period',
        ticks: (x, measure) => timeTicks(buckets, interval, x, measure, weekStart, locale),
        title,
        incompleteFrom: incompleteFrom(buckets, interval, timezone, now),
      },
      marks: annotations
        .map((note) => ({ index: bucketOf(note.date, buckets, interval, timezone), text: note.content, note }))
        .filter(({ index }) => index >= 0),
    }
  }, [text, interval, timezone, weekStart, locale, now, annotations])
}
