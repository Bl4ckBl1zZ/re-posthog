import { createRoute, lazyRouteComponent, notFound, redirect } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchFlag, searchNumber, searchOneOf, searchText } from '@/lib/search'

const ALERT_ORDERS = ['name', '-name', 'last_checked_at', '-last_checked_at', 'last_notified_at', '-last_notified_at'] as const
export const SUBSCRIPTION_ORDERS = [
  'title',
  '-title',
  'next_delivery_date',
  '-next_delivery_date',
  'created_by',
  '-created_by',
  'created_at',
  '-created_at',
] as const
export const SUBSCRIPTION_TABS = ['all', 'mine', 'dashboard', 'insight'] as const

export interface AlertsSearch {
  /** The one that is open. PostHog calls it `alert_id`, and so do links in its mails. */
  alert?: string | undefined
  /** Read above. It would stay in the address, and open the alert again. */
  alert_id?: undefined
  /** Only those of one insight or dashboard. */
  insight?: number | undefined
  dashboard?: number | undefined
  search?: string | undefined
  /** UUID of a member. */
  created_by?: string | undefined
  order?: (typeof ALERT_ORDERS)[number] | undefined
  /** Subscriptions were a tab of this page, and links to them are in mails that were sent. */
  tab?: 'subscriptions' | undefined
  subscription?: number | undefined
}

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'alerts',
  validateSearch: (search: Record<string, unknown>): AlertsSearch => ({
    alert: searchText(search.alert) ?? searchText(search.alert_id),
    alert_id: undefined,
    insight: searchNumber(search.insight),
    dashboard: searchNumber(search.dashboard),
    search: searchText(search.search),
    created_by: searchText(search.created_by),
    order: searchOneOf(search.order, ALERT_ORDERS),
    tab: searchOneOf(search.tab, ['subscriptions']),
    subscription: searchNumber(search.subscription),
  }),
  beforeLoad: ({ search: { tab, subscription }, params: { teamId } }) => {
    if (subscription !== undefined) {
      const params = { teamId, subscriptionId: subscription }
      throw redirect({ to: '/project/$teamId/subscriptions/$subscriptionId', params, replace: true })
    }
    if (tab === 'subscriptions') throw redirect({ to: '/project/$teamId/subscriptions', params: { teamId }, replace: true })
  },
  component: lazyRouteComponent(() => import('./alerts-page'), 'AlertsPage'),
})

export interface SubscriptionsSearch {
  tab?: (typeof SUBSCRIPTION_TABS)[number] | undefined
  search?: string | undefined
  channel?: 'email' | 'slack' | 'teams' | undefined
  created_by?: string | undefined
  order?: (typeof SUBSCRIPTION_ORDERS)[number] | undefined
  /** Only those of one insight or dashboard. */
  insight?: number | undefined
  dashboard?: number | undefined
  /** Opens the form for a new one. */
  create?: boolean | undefined
}

const subscriptions = createRoute({
  getParentRoute: () => projectRoute,
  path: 'subscriptions',
  validateSearch: (search: Record<string, unknown>): SubscriptionsSearch => ({
    tab: searchOneOf(search.tab, SUBSCRIPTION_TABS),
    search: searchText(search.search),
    channel: searchOneOf(search.channel, ['email', 'slack', 'teams']),
    created_by: searchText(search.created_by),
    order: searchOneOf(search.order, SUBSCRIPTION_ORDERS),
    insight: searchNumber(search.insight),
    dashboard: searchNumber(search.dashboard),
    create: searchFlag(search.create),
  }),
  component: lazyRouteComponent(() => import('./subscriptions-page'), 'SubscriptionsPage'),
})

const subscription = createRoute({
  getParentRoute: () => projectRoute,
  path: 'subscriptions/$subscriptionId',
  params: {
    parse: ({ subscriptionId }) => {
      if (!/^\d{1,15}$/.test(subscriptionId)) throw notFound()
      return { subscriptionId: Number(subscriptionId) }
    },
    stringify: ({ subscriptionId }) => ({ subscriptionId: String(subscriptionId) }),
  },
  component: lazyRouteComponent(() => import('./subscription-page'), 'SubscriptionPage'),
})

/** PostHog has the form for a new one behind an address of its own. */
const newSubscription = createRoute({
  getParentRoute: () => projectRoute,
  path: 'subscriptions/new',
  beforeLoad: ({ params }) => {
    throw redirect({ to: '/project/$teamId/subscriptions', params, search: { create: true }, replace: true })
  },
})

export const routes = [list, subscriptions, newSubscription, subscription] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    alerts: typeof routes
  }
}
