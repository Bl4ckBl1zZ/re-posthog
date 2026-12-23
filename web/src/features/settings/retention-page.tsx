import { useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Button } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Panel } from '@/components/page'
import { toast } from '@/components/toast'
import { formatDate, formatNumber } from '@/lib/format'

import { environmentQuery, updateEnvironment } from './api'
import { EnvironmentForm, EnvironmentPage } from './environment-form'

const DAY = 86_400
const MAX_DAYS = 36_500

export function RetentionPage() {
  return (
    <EnvironmentPage title="Data retention" description="How long data of this project is kept.">
      {(settings, disabled) => {
        const { replay_retention_days, drop_events_older_than_seconds: oldest } = settings
        return (
          <>
            <EnvironmentForm
              title="Limits"
              disabled={disabled}
              saved={{
                replay: String(replay_retention_days),
                events: oldest === null || oldest === undefined ? '' : String(oldest / DAY),
              }}
              toChange={({ replay, events }) => ({
                ...(replay !== undefined && { replay_retention_days: Number(replay) }),
                ...(events !== undefined && {
                  drop_events_older_than_seconds: events === '' ? null : Math.round(Number(events) * DAY),
                }),
              })}
            >
              {(values, edit) => (
                <>
                  <TextField
                    label="Keep recordings for, in days"
                    name="replay_retention_days"
                    hint="Applies to new recordings."
                    type="number"
                    min={1}
                    max={3650}
                    required
                    value={values.replay}
                    onValueChange={(replay) => edit({ replay })}
                    disabled={disabled}
                  />
                  <TextField
                    label="Refuse events older than, in days"
                    name="drop_events_older_than_seconds"
                    hint="By the time of the event when it arrives. Empty means that all are taken."
                    type="number"
                    min={1}
                    max={MAX_DAYS}
                    step="any"
                    value={values.events}
                    onValueChange={(events) => edit({ events })}
                    disabled={disabled}
                  />
                </>
              )}
            </EnvironmentForm>
            <DeleteOldEvents saved={settings.event_retention_days ?? null} disabled={disabled} />
          </>
        )
      }}
    </EnvironmentPage>
  )
}

/** Apart from the other limits, and with a question, since a wrong number here deletes for good. */
function DeleteOldEvents({ saved, disabled }: { saved: number | null; disabled: boolean }) {
  const { team, project } = useCurrentProject()
  const queryClient = useQueryClient()
  const [text, setText] = useState('')
  const [asked, setAsked] = useState<{ days: number; before: string }>()
  const [isOpen, setOpen] = useState(false)
  const save = useMutation({
    mutationFn: (days: number | null) => updateEnvironment(team.id, { event_retention_days: days }),
    onSuccess: (next, days) => {
      queryClient.setQueryData(environmentQuery(team.id).queryKey, next)
      setOpen(false)
      setText('')
      toast.success(days === null ? 'All events are kept' : `Events are kept for ${formatNumber(days)} days`)
    },
  })
  const ask = () => {
    const days = Number(text)
    if (days === saved) return
    // The server counts whole days in UTC.
    setAsked({ days, before: formatDate(new Date(Date.now() - days * DAY * 1000), 'UTC') })
    save.reset()
    setOpen(true)
  }
  return (
    <Panel
      title="Delete old events"
      description={
        saved === null
          ? 'Off. All events are kept.'
          : `On. Events are deleted when they are more than ${formatNumber(saved)} days old.`
      }
    >
      {!disabled && (
        <div className="flex max-w-lg flex-col gap-4">
          <Form onSubmit={ask} error={isOpen ? null : save.error}>
            <TextField
              label="Delete events after, in days"
              name="event_retention_days"
              hint="By the time of the event. Runs every day, but not while data is being moved from PostHog."
              type="number"
              min={1}
              max={MAX_DAYS}
              step={1}
              required
              value={text}
              onValueChange={setText}
            />
            <div className="flex flex-wrap gap-3">
              <Button type="submit" variant="danger">
                {saved === null ? 'Turn on deletion' : 'Change limit'}
              </Button>
              {saved !== null && (
                <Button type="button" loading={save.isPending && !isOpen} onClick={() => save.mutate(null)}>
                  Keep all events
                </Button>
              )}
            </div>
          </Form>
        </div>
      )}
      {asked && (
        <ConfirmDialog
          open={isOpen}
          onOpenChange={setOpen}
          title="Delete old events?"
          confirmLabel="Delete old events"
          typeToConfirm={project.name}
          onConfirm={() => save.mutate(asked.days)}
          pending={save.isPending}
          error={save.error}
        >
          All events of {project.name} from before {asked.before} are deleted, and from then on every day those that are
          more than {formatNumber(asked.days)} days old. This can start within minutes and cannot be undone.
        </ConfirmDialog>
      )}
    </Panel>
  )
}
