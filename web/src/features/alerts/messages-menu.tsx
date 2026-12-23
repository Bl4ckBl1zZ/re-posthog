import { useQueryClient } from '@tanstack/react-query'
import { Bell, List, Mail } from 'lucide-react'
import { lazy, Suspense, useState } from 'react'

import { useTeamId } from '@/app/session'
import { IconButton } from '@/components/button'
import { Menu, MenuItem, MenuLink, MenuSeparator } from '@/components/menu'
import { toast } from '@/components/toast'

import { alertsKey, type Source, subscriptionsKey } from './api'
import { kindOf } from './values'

const AlertDialog = lazy(async () => ({ default: (await import('./alert-form')).AlertDialog }))
const SubscriptionDialog = lazy(async () => ({ default: (await import('./subscription-form')).SubscriptionDialog }))

interface MessagesMenuProps {
  kind: 'insight' | 'dashboard'
  /** As it is saved, since that is what is watched and sent. */
  source: Source
}

/** Makes an alert or a subscription for what is on the page. */
export function MessagesMenu({ kind, source }: MessagesMenuProps) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const [open, setOpen] = useState<'alert' | 'subscription' | null>(null)
  const close = () => setOpen(null)
  const saved = (title: string, key: readonly unknown[]) => {
    close()
    void queryClient.invalidateQueries({ queryKey: key })
    toast.success(title, 'It is on the page Alerts.')
  }
  const canWatch = kind === 'insight' && kindOf(source.query) !== null
  const only = kind === 'insight' ? { insight: source.id } : { dashboard: source.id }
  const list = (tab: 'alerts' | 'subscriptions') => ({
    to: '/project/$teamId/alerts' as const,
    params: { teamId },
    search: { tab, ...only },
  })
  return (
    <>
      <Menu align="end" trigger={<IconButton label="Alerts and subscriptions" icon={<Bell size={16} aria-hidden />} />}>
        {canWatch && (
          <MenuItem icon={<Bell size={14} aria-hidden />} onSelect={() => setOpen('alert')}>
            New alert
          </MenuItem>
        )}
        <MenuItem icon={<Mail size={14} aria-hidden />} onSelect={() => setOpen('subscription')}>
          New subscription
        </MenuItem>
        <MenuSeparator />
        {canWatch && (
          <MenuLink icon={<List size={14} aria-hidden />} link={list('alerts')}>
            Its alerts
          </MenuLink>
        )}
        <MenuLink icon={<List size={14} aria-hidden />} link={list('subscriptions')}>
          Its subscriptions
        </MenuLink>
      </Menu>
      <Suspense>
        {open === 'alert' && (
          <AlertDialog
            alert={null}
            source={source}
            onClose={close}
            onSaved={() => saved('Alert created', alertsKey(teamId))}
          />
        )}
        {open === 'subscription' && (
          <SubscriptionDialog
            subscription={null}
            source={{ kind, ...source }}
            onClose={close}
            onSaved={() => saved('Subscription created', subscriptionsKey(teamId))}
          />
        )}
      </Suspense>
    </>
  )
}
