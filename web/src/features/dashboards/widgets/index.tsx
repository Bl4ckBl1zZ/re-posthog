import { type ComponentType, lazy, Suspense } from 'react'

import { Skeleton } from '@/components/states'

import { TileFrame } from '../tile'
import type { WidgetProps } from './frame'

const list = (name: 'RecordingsWidget' | 'IssuesWidget' | 'EventsWidget' | 'ExperimentsWidget' | 'LogsWidget') =>
  lazy(async () => ({ default: (await import('./lists'))[name] }))
const results = (name: 'ExperimentResultsWidget' | 'SurveyResultsWidget') =>
  lazy(async () => ({ default: (await import('./results'))[name] }))

/** By PostHog's name of the kind. The others have nothing here that they could show. */
const WIDGETS: Record<string, ComponentType<WidgetProps>> = {
  session_replay_list: list('RecordingsWidget'),
  error_tracking_list: list('IssuesWidget'),
  activity_events_list: list('EventsWidget'),
  experiments_list: list('ExperimentsWidget'),
  logs_list: list('LogsWidget'),
  experiment_results: results('ExperimentResultsWidget'),
  survey_results: results('SurveyResultsWidget'),
}

/** Its code comes when somebody opens it. */
export const WidgetDialog = lazy(async () => ({ default: (await import('./edit')).WidgetDialog }))

export const AddWidgetsDialog = lazy(async () => ({ default: (await import('./edit')).AddWidgetsDialog }))

export const hasList = (kind: string) => Object.hasOwn(WIDGETS, kind)

export function Widget(props: WidgetProps) {
  const Kind = WIDGETS[props.kind]
  if (!Kind) return null
  return (
    <Suspense fallback={<TileFrame {...props.frame}>{() => <Skeleton className="m-3 h-24" />}</TileFrame>}>
      <Kind {...props} />
    </Suspense>
  )
}
