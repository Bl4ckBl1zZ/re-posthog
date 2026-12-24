import { useQuery } from '@tanstack/react-query'
import { Bell, Mail } from 'lucide-react'
import { lazy, Suspense, useState } from 'react'

import { useTeamId } from '@/app/session'
import { IconButton } from '@/components/button'
import { Menu, MenuItem } from '@/components/menu'

import { insightAlertsQuery, type Source, subscriptionsOfQuery } from './api'
import { kindOf } from './insight-facts'

const ManageAlerts = lazy(async () => ({ default: (await import('./manage-alerts')).ManageAlerts }))
const ManageSubscriptions = lazy(async () => ({ default: (await import('./manage-subscriptions')).ManageSubscriptions }))

interface MessagesMenuProps {
  kind: 'insight' | 'dashboard'
  /** As it is saved, since that is what is watched and sent. */
  source: Source
}

const withCount = (label: string, count: number | undefined) => (count ? `${label} (${count})` : label)

/** Alerts and subscriptions of what is on the page, in one button. `AlertButton` and `SubscriptionButton` are single ones. */
export function MessagesMenu({ kind, source }: MessagesMenuProps) {
  const teamId = useTeamId()
  const [open, setOpen] = useState<'alerts' | 'subscriptions' | null>(null)
  const canWatch = kind === 'insight' && kindOf(source.query) !== null
  const alerts = useQuery({ ...insightAlertsQuery(teamId, source.id), enabled: canWatch })
  const subscriptions = useQuery(subscriptionsOfQuery(teamId, kind, source.id))
  const count = (alerts.data?.length ?? 0) + (subscriptions.data?.length ?? 0)
  const close = () => setOpen(null)
  return (
    <>
      <Menu
        align="end"
        trigger={<IconButton label={withCount('Alerts and subscriptions', count)} icon={<Bell size={16} aria-hidden />} />}
      >
        {canWatch && (
          <MenuItem icon={<Bell size={14} aria-hidden />} onSelect={() => setOpen('alerts')}>
            {withCount('Alerts', alerts.data?.length)}
          </MenuItem>
        )}
        <MenuItem icon={<Mail size={14} aria-hidden />} onSelect={() => setOpen('subscriptions')}>
          {withCount('Subscriptions', subscriptions.data?.length)}
        </MenuItem>
      </Menu>
      <Suspense>
        {open === 'alerts' && <ManageAlerts insightId={source.id} onClose={close} />}
        {open === 'subscriptions' && (
          <ManageSubscriptions kind={kind} id={source.id} name={source.name || `Untitled ${kind}`} onClose={close} />
        )}
      </Suspense>
    </>
  )
}
