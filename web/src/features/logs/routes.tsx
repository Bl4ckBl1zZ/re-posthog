import { createRoute, lazyRouteComponent, redirect } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'

import { readLogsSearch, readOperationSearch, readTracesSearch } from './search'
import { fromOldLogs, fromOldTraces } from './views'

export type { LogsSearch, TracesSearch } from './search'

type Raw = Record<string, unknown>

const logs = createRoute({
  getParentRoute: () => projectRoute,
  path: 'logs',
  validateSearch: readLogsSearch,
  beforeLoad: ({ location, params }) => {
    const old = fromOldLogs(location.search)
    if (old === null) return
    if (old.page === 'logs') throw redirect({ to: '/project/$teamId/logs', params, search: old.search, replace: true })
    if (old.page === 'alerts') {
      if (old.alert === undefined) throw redirect({ to: '/project/$teamId/logs/alerts', params, replace: true })
      throw redirect({ to: '/project/$teamId/logs/alerts/$alertId', params: { ...params, alertId: old.alert }, replace: true })
    }
    throw redirect({ to: old.page === 'sql' ? '/project/$teamId/logs/sql' : '/project/$teamId/logs/settings', params, replace: true })
  },
  component: lazyRouteComponent(() => import('./logs-page'), 'LogsPage'),
})

const alerts = createRoute({
  getParentRoute: () => projectRoute,
  path: 'logs/alerts',
  component: lazyRouteComponent(() => import('./alerts-page'), 'LogsAlertsPage'),
})

const alert = createRoute({
  getParentRoute: () => projectRoute,
  path: 'logs/alerts/$alertId',
  // A new one is made in a window over the list.
  beforeLoad: ({ params: { teamId, alertId } }) => {
    if (alertId === 'new') throw redirect({ to: '/project/$teamId/logs/alerts', params: { teamId }, replace: true })
  },
  component: lazyRouteComponent(() => import('./alert-page'), 'LogsAlertPage'),
})

const sql = createRoute({
  getParentRoute: () => projectRoute,
  path: 'logs/sql',
  component: lazyRouteComponent(() => import('./sql-page'), 'LogsSqlPage'),
})

const settings = createRoute({
  getParentRoute: () => projectRoute,
  path: 'logs/settings',
  component: lazyRouteComponent(() => import('./settings-page'), 'LogsSettingsPage'),
})

/** `new`, or the id of a rule. */
const dropRule = createRoute({
  getParentRoute: () => projectRoute,
  path: 'logs/drop-rules/$ruleId',
  component: lazyRouteComponent(() => import('./drop-rule-page'), 'DropRulePage'),
})

const traces = createRoute({
  getParentRoute: () => projectRoute,
  path: 'traces',
  validateSearch: readTracesSearch,
  beforeLoad: ({ location, params }) => {
    const search = fromOldTraces(location.search)
    if (search !== null) throw redirect({ to: '/project/$teamId/traces', params, search, replace: true })
  },
  component: lazyRouteComponent(() => import('./traces-page'), 'TracesPage'),
})

const operation = createRoute({
  getParentRoute: () => projectRoute,
  path: 'traces/operation',
  validateSearch: readOperationSearch,
  component: lazyRouteComponent(() => import('./operation-page'), 'OperationPage'),
})

const trace = createRoute({
  getParentRoute: () => projectRoute,
  path: 'traces/$traceId',
  validateSearch: (search: Raw): { span?: string | undefined; ts?: string | undefined } => {
    const { span, ts } = readTracesSearch(search)
    return { span, ts }
  },
  component: lazyRouteComponent(() => import('./trace-page'), 'TracePage'),
})

export const routes = [logs, alerts, alert, sql, settings, dropRule, traces, operation, trace] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    logs: typeof routes
  }
}
