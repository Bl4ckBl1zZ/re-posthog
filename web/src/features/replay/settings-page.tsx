import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { useEdits } from '@/lib/use-edits'

import { type RecordingSettings, recordingSettingsQuery, updateRecordingSettings } from './api'
import { badPattern, toBody, toValues } from './settings'
import { Triggers } from './triggers'

export function SettingsPage() {
  const { team, isProjectAdmin } = useCurrentProject()
  const settings = useQuery(recordingSettingsQuery(team.id))
  return (
    <>
      <PageHeader
        title="Recording settings"
        description="SDKs get these when they start. People who are on your pages now keep the old ones until they load a page again."
        back={
          <Link to="/project/$teamId/replay" params={{ teamId: team.id }} className="hover:text-text hover:underline">
            Session replay
          </Link>
        }
      />
      {settings.isPending && <LoadingState />}
      {settings.isError && <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />}
      {settings.data && (
        <div className="flex flex-col gap-5">
          {!isProjectAdmin && <Banner>Only administrators can change these settings.</Banner>}
          <Settings key={team.id} saved={settings.data} disabled={!isProjectAdmin} />
        </div>
      )}
    </>
  )
}

function Settings({ saved, disabled }: { saved: RecordingSettings; disabled: boolean }) {
  const { team } = useCurrentProject()
  const queryClient = useQueryClient()
  const { values, changed, isDirty, edit, onSaved } = useEdits(toValues(saved))
  const save = useMutation({
    mutationFn: (sent: typeof changed) => updateRecordingSettings(team.id, toBody(sent, saved)),
    onSuccess: (next, sent) => {
      queryClient.setQueryData(recordingSettingsQuery(team.id).queryKey, next)
      onSaved(sent)
      void queryClient.invalidateQueries({ queryKey: ['environment', team.id] })
      toast.success('Recording settings saved')
    },
  })
  const box = (name: keyof typeof values & ('enabled' | 'console' | 'requests' | 'canvas' | 'headers' | 'bodies' | 'maskInputs')) => ({
    checked: values[name],
    onChange: (next: boolean) => edit({ [name]: next }),
    disabled,
  })
  const text = (name: 'sample' | 'minimum' | 'retention' | 'maskText') => ({
    value: values[name],
    onValueChange: (next: string) => edit({ [name]: next }),
    disabled,
  })
  const isBad = [values.triggerUrls, values.blockedUrls].some((text) => badPattern(text) !== undefined)
  return (
    <div className="max-w-2xl">
      <Form onSubmit={() => save.mutate(changed)} error={save.error}>
        <UnsavedGuard when={isDirty} />
        <Panel title="What is recorded">
          <div className="flex flex-col gap-4">
            <Switch label="Record sessions" {...box('enabled')} />
            <TextField
              label="Share of sessions (percent)"
              hint="100 records every session."
              type="number"
              min={0}
              max={100}
              step="any"
              required
              {...text('sample')}
            />
            <TextField
              label="Shortest session (seconds)"
              hint="Shorter ones are not sent."
              type="number"
              min={0}
              max={30}
              step={1}
              required
              {...text('minimum')}
            />
            <Field label="Only on these sites" hint="One per line, such as https://example.com. Empty for all.">
              <TextArea
                rows={3}
                value={values.domains}
                onChange={(event) => edit({ domains: event.target.value })}
                disabled={disabled}
              />
            </Field>
            <Switch label="Console messages" {...box('console')} />
            <Switch label="Requests" hint="Their addresses, times and results." {...box('requests')} />
            <Switch label="Canvases" hint="Such as charts, maps and games. What they show is not masked, and makes recordings larger." {...box('canvas')} />
            <Switch label="Headers of requests" hint="They can hold keys." {...box('headers')} />
            <Switch label="Contents of requests and answers" hint="They can hold personal data." {...box('bodies')} />
          </div>
        </Panel>
        <Triggers values={values} edit={edit} disabled={disabled} />
        <Panel title="Privacy" description="Masked text never leaves the browser.">
          <div className="flex flex-col gap-4">
            <Switch label="Mask everything people type" hint="Passwords are always masked." {...box('maskInputs')} />
            <TextField
              label="Mask the text of these elements"
              hint="A CSS selector, such as .private. Use * for all text."
              autoComplete="off"
              mono
              {...text('maskText')}
            />
          </div>
        </Panel>
        <Panel title="Storage">
          <TextField
            label="Keep recordings for (days)"
            hint="Applies to new recordings: those that are here keep the day on which they end. To delete old ones, choose the dates in the list, tick them and press “Delete”. Those in playlists stay."
            type="number"
            min={1}
            max={3650}
            step={1}
            required
            {...text('retention')}
          />
        </Panel>
        {!disabled && (
          <div>
            <Button type="submit" variant="primary" loading={save.isPending} disabled={!isDirty || isBad}>
              Save
            </Button>
          </div>
        )}
      </Form>
    </div>
  )
}
