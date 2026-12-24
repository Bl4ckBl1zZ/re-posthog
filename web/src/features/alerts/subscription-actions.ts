import { useQueryClient } from '@tanstack/react-query'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { toast } from '@/components/toast'

import { type Subscription, subscriptionsKey, testSubscription, updateSubscription } from './api'

export const subscriptionName = ({ title, resource_name }: Pick<Subscription, 'title' | 'resource_name'>) =>
  title?.trim() || resource_name?.trim() || 'Untitled subscription'

/** What can be done with a subscription, in the list, on its page and in the dialog of an insight. */
export function useSubscriptionActions() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const refresh = () => client.invalidateQueries({ queryKey: subscriptionsKey(teamId) })
  const onError = (error: Error) => void toast.error(error.message)
  const toggle = useMutation({
    // Switching it on sends nothing: the next one comes when it is planned.
    mutationFn: ({ id, enabled }: Pick<Subscription, 'id' | 'enabled'>) => updateSubscription(teamId, id, { enabled, send_test_now: false }),
    onSuccess: refresh,
    onError,
  })
  const test = useMutation({
    mutationFn: ({ id }: Pick<Subscription, 'id'>) => testSubscription(teamId, id),
    onSuccess: async () => {
      toast.success('Test delivery started')
      await refresh()
    },
    onError,
  })
  const restore = useMutation({
    mutationFn: ({ id }: Pick<Subscription, 'id'>) => updateSubscription(teamId, id, { deleted: false, send_test_now: false }),
    onSuccess: async () => {
      await refresh()
      toast.success('Subscription restored')
    },
    onError,
  })
  const remove = useMutation({
    mutationFn: ({ id }: Subscription) => updateSubscription(teamId, id, { deleted: true }),
    onSuccess: async (_, subscription) => {
      toast.undoable(`${subscriptionName(subscription)} deleted`, () => restore.mutate(subscription))
      await refresh()
    },
    onError,
  })
  return { toggle, test, remove, refresh }
}
