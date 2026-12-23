import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useMe, useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'

import {
  createSubscription,
  FREQUENCIES,
  type Frequency,
  type Subscription,
  type SubscriptionInput,
  type TargetType,
  updateSubscription,
} from './api'
import { SourcePicker } from './source-picker'
import { difference } from './values'

const DAYS = ['monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday', 'sunday'].map((day) => ({
  value: day,
  label: day.charAt(0).toUpperCase() + day.slice(1),
}))

interface Values {
  title: string
  kind: 'insight' | 'dashboard'
  source: number | null
  target: TargetType
  address: string
  frequency: Frequency
  interval: string
  days: string[]
  /** As in a `datetime-local` input, in UTC. */
  start: string
}

/** The next full hour. */
function soon() {
  const time = new Date()
  time.setUTCHours(time.getUTCHours() + 1, 0)
  return time.toISOString().slice(0, 16)
}

const toValues = (subscription: Subscription | null, email: string): Values => ({
  title: subscription?.title ?? '',
  kind: subscription?.resource_type ?? 'insight',
  source: subscription?.insight ?? subscription?.dashboard ?? null,
  target: subscription?.target_type ?? 'email',
  address: subscription?.target_value ?? email,
  frequency: subscription?.frequency ?? 'weekly',
  interval: String(subscription?.interval ?? 1),
  days: subscription?.byweekday ?? [],
  start: subscription ? new Date(subscription.start_date).toISOString().slice(0, 16) : soon(),
})

const toInput = (values: Values): Omit<SubscriptionInput, 'enabled' | 'send_test_now'> => ({
  title: values.title,
  ...(values.source !== null && { [values.kind]: values.source }),
  target_type: values.target,
  target_value: values.address,
  frequency: values.frequency,
  interval: Number(values.interval),
  byweekday: values.days.length > 0 ? values.days : null,
  start_date: `${values.start}:00Z`,
})

interface SubscriptionDialogProps {
  /** The one to change, or null for a new one. */
  subscription: Subscription | null
  onClose: () => void
  onSaved: (subscription: Subscription) => void
}

export function SubscriptionDialog({ subscription, onClose, onSaved }: SubscriptionDialogProps) {
  const teamId = useTeamId()
  const me = useMe()
  const [before] = useState(() => toValues(subscription, me.email))
  const [values, setValues] = useState(before)
  const [sendNow, setSendNow] = useState(subscription === null)
  const edit = (next: Partial<Values>) => setValues((now) => ({ ...now, ...next }))
  const save = useMutation({
    mutationFn: () => {
      const input = toInput(values)
      if (!subscription) return createSubscription(teamId, { ...input, enabled: true, send_test_now: sendNow })
      const changed = difference(input, toInput(before))
      return updateSubscription(teamId, subscription.id, { ...changed, send_test_now: sendNow })
    },
    onSuccess: onSaved,
  })
  const isSlack = values.target === 'slack'
  return (
    <Dialog
      open
      sticky
      size="lg"
      closable={!save.isPending}
      onOpenChange={(open) => !open && onClose()}
      title={subscription ? 'Change subscription' : 'New subscription'}
      description="Sends results as tables, with a link to open them here."
    >
      <Form<object> onSubmit={() => save.mutate()} error={save.error}>
        <TextField
          label="Name"
          name="title"
          maxLength={100}
          hint="Optional. It is the subject of the message."
          value={values.title}
          onValueChange={(title) => edit({ title })}
        />
        <div className="grid gap-4 sm:grid-cols-[10rem_1fr]">
          <Field label="Send">
            <Select
              options={[
                { value: 'insight', label: 'An insight' },
                { value: 'dashboard', label: 'A dashboard' },
              ]}
              value={values.kind}
              onChange={(kind) => edit({ kind, source: null })}
            />
          </Field>
          <Field
            label={values.kind === 'insight' ? 'Insight' : 'Dashboard'}
            name={values.kind}
            hint={values.kind === 'dashboard' && 'Its first 6 insights are sent.'}
          >
            <SourcePicker
              key={values.kind}
              kind={values.kind}
              value={values.source}
              valueLabel={subscription?.resource_name ?? undefined}
              onChange={({ id }) => edit({ source: id })}
            />
          </Field>
          <Field label="By" name="target_type">
            <Select
              options={[
                { value: 'email', label: 'E-mail' },
                { value: 'slack', label: 'Slack' },
              ]}
              value={values.target}
              onChange={(target) => edit({ target, address: target === before.target ? before.address : '' })}
            />
          </Field>
          <TextField
            label={isSlack ? 'Webhook address' : 'Addresses'}
            name="target_value"
            required
            autoComplete="off"
            hint={
              isSlack
                ? 'From a Slack app with incoming webhooks. It is a secret, so only its host is shown later.'
                : 'With commas between them.'
            }
            value={values.address}
            onValueChange={(address) => edit({ address })}
          />
        </div>
        <div className="grid gap-4 sm:grid-cols-2">
          <TextField
            label="Every"
            name="interval"
            type="number"
            min={1}
            max={1000}
            required
            value={values.interval}
            onValueChange={(interval) => edit({ interval })}
          />
          <Field label="Unit" name="frequency">
            <Select options={FREQUENCIES} value={values.frequency} onChange={(frequency) => edit({ frequency })} />
          </Field>
        </div>
        {(values.frequency === 'daily' || values.frequency === 'weekly') && (
          <Field label="Only on" name="byweekday" hint="Optional.">
            <MultiCombobox options={DAYS} values={values.days} onChange={(days) => edit({ days })} placeholder="Any day" />
          </Field>
        )}
        <TextField
          label="First time"
          name="start_date"
          type="datetime-local"
          required
          hint="In UTC. The later ones come at the same time of the day."
          value={values.start}
          onValueChange={(start) => edit({ start })}
        />
        <Switch label="Send one now" checked={sendNow} onChange={setSendNow} />
        <DialogActions>
          <Button onClick={onClose} disabled={save.isPending}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" loading={save.isPending} disabled={values.source === null}>
            {subscription ? 'Save' : 'Create subscription'}
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
