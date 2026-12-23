import { type ReactNode, useState } from 'react'

import { Banner } from './banner'
import { Button } from './button'
import { TextField } from './field'
import { Form } from './form'

/** Those that the end of the move starts by itself. Until then people would get everything twice. */
const isWaiting = (note: string) => note.includes('migrate cutover --finish')

/** For something that came from PostHog and is off: why, what to do, and one button to start. */
export function MovedNote({ note, start, pending, children }: {
  note: string
  start?: () => void
  pending?: boolean
  children?: ReactNode
}) {
  return (
    <Banner tone="warning">
      <div className="flex flex-col items-start gap-2">
        <p>This was moved from PostHog and is off. {note}</p>
        {children}
        {start && !isWaiting(note) && (
          <Button size="sm" variant="primary" loading={pending ?? false} onClick={start}>
            Switch on
          </Button>
        )}
      </div>
    </Banner>
  )
}

/** Asks for the address of a channel that PostHog reached through its own app. */
export function SlackAddress({ channel, action, save, pending, error }: {
  channel: string
  action: string
  save: (address: string) => void
  pending: boolean
  error: Error | null
}) {
  const [address, setAddress] = useState('')
  return (
    <Form<object> onSubmit={() => save(address)} error={error}>
      <TextField
        label={`Webhook address for ${channel}`}
        name="address"
        type="url"
        required
        autoComplete="off"
        hint="From an app in Slack with incoming webhooks. It is a secret, so only its host is shown later."
        value={address}
        onValueChange={setAddress}
      />
      <div>
        <Button type="submit" size="sm" variant="primary" loading={pending}>
          {action}
        </Button>
      </div>
    </Form>
  )
}
