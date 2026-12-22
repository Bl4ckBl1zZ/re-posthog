import { mock as annotations } from '@/features/annotations/mock'
import { mock as auth } from '@/features/auth/mock'
import { mock as cohorts } from '@/features/cohorts/mock'
import { mock as dashboards } from '@/features/dashboards/mock'
import { mock as events } from '@/features/events/mock'
import { mock as flags } from '@/features/flags/mock'
import { mock as insights } from '@/features/insights/mock'
import { mock as persons } from '@/features/persons/mock'
import { mock as replay } from '@/features/replay/mock'
import { mock as settings } from '@/features/settings/mock'
import { mock as sql } from '@/features/sql/mock'

import { taxonomy } from './taxonomy'

/** Every feature is already here, so adding a mock only touches the feature. */
export const mockFeatures = [
  annotations,
  auth,
  cohorts,
  dashboards,
  events,
  flags,
  insights,
  persons,
  replay,
  settings,
  sql,
  taxonomy,
]
