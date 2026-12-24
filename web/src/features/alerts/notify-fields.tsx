import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Field, TextField } from '@/components/field'
import { Select } from '@/components/select'
import { toast } from '@/components/toast'
import { preflightQuery } from '@/features/auth/api'
import { membersQuery } from '@/features/settings/api'

import { addressProblem, hostOf } from './address'
import {
  addDestination,
  type Alert,
  alertsKey,
  DESTINATIONS,
  type Destination,
  destinationsQuery,
  type DestinationType,
  type NewDestination,
  removeDestination,
} from './api'

const labelOf = (value: DestinationType) => DESTINATIONS.find((item) => item.value === value)?.label ?? value

interface NotifyFieldsProps {
  /** The one that is changed, or null for a new one. */
  alert: Alert | null
  /** UUIDs of members who get an e-mail. */
  people: string[]
  onPeople: (people: string[]) => void
  /** Chats and webhooks that are added when the form is saved. */
  targets: NewDestination[]
  onTargets: (targets: NewDestination[]) => void
}

/** Who gets told. It stands in a form, so nothing in it is a form of its own. */
export function NotifyFields({ alert, people: chosen, onPeople, targets, onTargets }: NotifyFieldsProps) {
  const { organization } = useCurrentProject()
  const members = useQuery(membersQuery(organization.id))
  const preflight = useQuery(preflightQuery)
  // Someone who has left is still in the list, and can be taken out.
  const people = [
    ...(members.data ?? []).map(({ user }) => user),
    ...(alert?.subscribed_users ?? []).map(({ uuid, first_name, email }) => ({ uuid, name: first_name, email })),
  ].filter((person, index, all) => all.findIndex(({ uuid }) => uuid === person.uuid) === index)
  const cannotMail = preflight.data?.email_service_available === false
  return (
    <div className="flex flex-col gap-5">
      <Field label="E-mail" name="subscribed_users" hint="Members of the organization who get an e-mail when this alert fires.">
        <MultiCombobox
          options={people.map(({ uuid, name, email }) => ({ value: uuid, label: name || email, description: email }))}
          values={chosen}
          onChange={onPeople}
          loading={members.isPending}
          placeholder="Nobody"
        />
      </Field>
      {cannotMail && chosen.length > 0 && (
        <Banner tone="warning">This server cannot send e-mail. Add a chat or a webhook, or have the e-mail set up.</Banner>
      )}
      <Targets alert={alert} targets={targets} onTargets={onTargets} />
    </div>
  )
}

function Targets({ alert, targets, onTargets }: Pick<NotifyFieldsProps, 'alert' | 'targets' | 'onTargets'>) {
  const [type, setType] = useState<DestinationType>('slack')
  const [address, setAddress] = useState('')
  const [problem, setProblem] = useState<string>()
  const add = () => {
    const wrong = addressProblem(address)
    setProblem(wrong)
    if (wrong !== undefined) return
    onTargets([...targets, { type, webhook_url: address.trim() }])
    setAddress('')
  }
  return (
    <section aria-label="Chats and webhooks" className="flex flex-col gap-3">
      <h3 className="font-medium">Chats and webhooks</h3>
      {alert && <Stored alert={alert} />}
      {targets.length > 0 && (
        <ul aria-label="Added with this form" className="divide-y divide-line rounded-md border border-line">
          {targets.map((target, index) => (
            <li key={`${index}${target.webhook_url}`} className="flex items-center gap-2 px-3 py-1.5">
              <span className="font-medium">{labelOf(target.type)}</span>
              <span className="min-w-0 flex-1 truncate text-muted">{hostOf(target.webhook_url)}</span>
              <Badge>Added when saved</Badge>
              <IconButton
                size="sm"
                label={`Remove ${labelOf(target.type)} ${hostOf(target.webhook_url)}`}
                icon={<Trash2 size={14} aria-hidden />}
                onClick={() => onTargets(targets.filter((_, at) => at !== index))}
              />
            </li>
          ))}
        </ul>
      )}
      <div className="grid items-start gap-3 sm:grid-cols-[10rem_1fr_auto]">
        <Field label="Send to">
          <Select options={DESTINATIONS} value={type} onChange={setType} />
        </Field>
        <TextField
          label="Webhook address"
          name="destinations"
          type="url"
          autoComplete="off"
          hint="It is a secret, so only its host is shown later."
          error={problem}
          value={address}
          onValueChange={(next) => {
            setAddress(next)
            setProblem(undefined)
          }}
          onKeyDown={(event) => {
            if (event.key !== 'Enter') return
            // It would send the form around it.
            event.preventDefault()
            add()
          }}
        />
        <div className="sm:pt-6">
          <Button disabled={address.trim() === ''} onClick={add}>
            Add
          </Button>
        </div>
      </div>
    </section>
  )
}

/** Those that the alert has already. */
function Stored({ alert }: { alert: Alert }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const destinations = useQuery(destinationsQuery(team.id, alert.id))
  const refresh = () => client.invalidateQueries({ queryKey: alertsKey(team.id) })
  const remove = useMutation({
    mutationFn: (id: string) => removeDestination(team.id, alert.id, id),
    onSuccess: async () => {
      await refresh()
      toast.success('Removed')
    },
    onError: (error) => void toast.error(error.message),
  })
  if (destinations.error) return <Banner tone="danger">{destinations.error.message}</Banner>
  if (!destinations.data || destinations.data.length === 0) return null
  return (
    <ul aria-label="Chats and webhooks" className="divide-y divide-line rounded-md border border-line">
      {destinations.data.map((destination) => (
        <li key={destination.id} className="flex flex-wrap items-center gap-2 px-3 py-1.5">
          <span className="font-medium">{labelOf(destination.type)}</span>
          <span className="min-w-0 flex-1 truncate text-muted">{destination.webhook_url}</span>
          <IconButton
            size="sm"
            label={`Remove ${labelOf(destination.type)} ${destination.webhook_url}`}
            icon={<Trash2 size={14} aria-hidden />}
            loading={remove.isPending && remove.variables === destination.id}
            onClick={() => remove.mutate(destination.id)}
          />
          {destination.needs_address && <MissingAddress alert={alert} destination={destination} onSaved={refresh} />}
        </li>
      ))}
    </ul>
  )
}

function MissingAddress({ alert, destination, onSaved }: { alert: Alert; destination: Destination; onSaved: () => Promise<unknown> }) {
  const { team } = useCurrentProject()
  const [address, setAddress] = useState('')
  const [problem, setProblem] = useState<string>()
  const save = useMutation({
    mutationFn: () => addDestination(team.id, alert.id, { type: destination.type, webhook_url: address.trim(), replaces: destination.id }),
    onSuccess: onSaved,
    onError: (error) => setProblem(error.message),
  })
  const submit = () => {
    const wrong = addressProblem(address)
    setProblem(wrong)
    if (wrong === undefined) save.mutate()
  }
  return (
    <div className="flex w-full flex-col gap-2 pb-1">
      <p>PostHog posted to {destination.webhook_url} with its own app. It gets nothing until it has an address.</p>
      <TextField
        label={`Webhook address for ${destination.webhook_url}`}
        type="url"
        autoComplete="off"
        hint="From an app in Slack with incoming webhooks. It is a secret, so only its host is shown later."
        error={problem}
        value={address}
        onValueChange={(next) => {
          setAddress(next)
          setProblem(undefined)
        }}
        onKeyDown={(event) => {
          if (event.key !== 'Enter') return
          event.preventDefault()
          submit()
        }}
      />
      <div>
        <Button size="sm" loading={save.isPending} disabled={address.trim() === ''} onClick={submit}>
          Save address
        </Button>
      </div>
    </div>
  )
}
