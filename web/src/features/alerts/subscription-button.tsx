import { useQuery } from '@tanstack/react-query'
import { Mail } from 'lucide-react'
import { lazy, type ReactNode, Suspense, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'

import { subscriptionsOfQuery } from './api'

const ManageSubscriptions = lazy(async () => ({ default: (await import('./manage-subscriptions')).ManageSubscriptions }))

interface SubscriptionButtonProps {
  kind: 'insight' | 'dashboard'
  id: number
  name: string
  /** Draws something else that opens it, such as an entry of a menu or of the panel at the right. */
  render?: ((open: () => void, count: number | undefined) => ReactNode) | undefined
  size?: 'sm' | 'md' | undefined
}

/** Opens the subscriptions of an insight or a dashboard over the page, and says how many there are. */
export function SubscriptionButton({ kind, id, name, render, size = 'md' }: SubscriptionButtonProps) {
  const { data } = useQuery(subscriptionsOfQuery(useTeamId(), kind, id))
  const [open, setOpen] = useState(false)
  const show = () => setOpen(true)
  const count = data?.length
  return (
    <>
      {render?.(show, count) ?? (
        <Button size={size} icon={<Mail size={14} aria-hidden />} onClick={show}>
          Subscribe
          {count !== undefined && count > 0 && <span className="rounded-sm bg-sunken px-1 text-xs text-muted tabular-nums">{count}</span>}
        </Button>
      )}
      <Suspense>{open && <ManageSubscriptions kind={kind} id={id} name={name} onClose={() => setOpen(false)} />}</Suspense>
    </>
  )
}
