import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { ConfirmDialog } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { Select } from '@/components/select'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { meQuery } from '@/features/auth/api'
import { useEdits } from '@/lib/use-edits'

import { deleteProject, environmentQuery, type EnvironmentSettings, updateEnvironment, updateProject } from './api'

/** Browsers list some zones by names that were given up long ago. */
const RENAMED: Record<string, string> = {
  'Africa/Asmera': 'Africa/Asmara',
  'America/Buenos_Aires': 'America/Argentina/Buenos_Aires',
  'America/Godthab': 'America/Nuuk',
  'Asia/Calcutta': 'Asia/Kolkata',
  'Asia/Katmandu': 'Asia/Kathmandu',
  'Asia/Rangoon': 'Asia/Yangon',
  'Asia/Saigon': 'Asia/Ho_Chi_Minh',
  'Atlantic/Faeroe': 'Atlantic/Faroe',
  'Europe/Kiev': 'Europe/Kyiv',
  'Pacific/Ponape': 'Pacific/Pohnpei',
  'Pacific/Truk': 'Pacific/Chuuk',
}

const ZONES = [
  ...new Set(['UTC', ...Intl.supportedValuesOf('timeZone').map((zone) => RENAMED[zone] ?? zone)]),
].map((zone) => ({
  value: zone,
  label: zone.replaceAll('_', ' '),
}))

export function ProjectPage() {
  const { team, project, isAdmin, isProjectAdmin } = useCurrentProject()
  const settings = useQuery(environmentQuery(team.id))
  return (
    <>
      <PageHeader title="Project settings" description={`These apply to everyone who works on ${project.name}.`} />
      {settings.isPending && <LoadingState />}
      {settings.isError && <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />}
      {settings.data && (
        <div className="flex flex-col gap-5">
          {!isProjectAdmin && <Banner>Only administrators can change these settings.</Banner>}
          <NamePanel key={project.id} disabled={!isProjectAdmin} />
          <DataPanel key={`data-${team.id}`} settings={settings.data} disabled={!isProjectAdmin} />
          {isAdmin && <DeletePanel />}
        </div>
      )}
    </>
  )
}

function NamePanel({ disabled }: { disabled: boolean }) {
  const { project } = useCurrentProject()
  const queryClient = useQueryClient()
  const { values, isDirty, edit, onSaved } = useEdits({ name: project.name })
  const save = useMutation({
    mutationFn: (values: { name: string }) => updateProject(project.id, values),
    onSuccess: async (_, sent) => {
      await queryClient.invalidateQueries({ queryKey: meQuery.queryKey })
      onSaved(sent)
      toast.success('Project name saved')
    },
  })
  return (
    <Panel title="Name">
      <div className="max-w-lg">
        <Form onSubmit={() => save.mutate(values)} error={save.error}>
          <UnsavedGuard when={isDirty} />
          <TextField
            label="Name"
            name="name"
            required
            maxLength={64}
            value={values.name}
            onValueChange={(name) => edit({ name })}
            disabled={disabled}
          />
          {!disabled && (
            <div>
              <Button type="submit" loading={save.isPending} disabled={!isDirty}>
                Rename project
              </Button>
            </div>
          )}
        </Form>
      </div>
    </Panel>
  )
}

function DataPanel({ settings, disabled }: { settings: EnvironmentSettings; disabled: boolean }) {
  const { team, organization } = useCurrentProject()
  const hasMore = organization.teams.filter(({ project_id }) => project_id === team.project_id).length > 1
  const queryClient = useQueryClient()
  const { values, changed, isDirty, edit, onSaved } = useEdits({
    timezone: settings.timezone,
    week_start_day: settings.week_start_day,
    anonymize_ips: settings.anonymize_ips,
    /** One per line, as it is typed. */
    app_urls: settings.app_urls.join('\n'),
  })
  const save = useMutation({
    mutationFn: ({ app_urls, ...rest }: typeof changed) =>
      updateEnvironment(team.id, {
        ...rest,
        ...(app_urls !== undefined && { app_urls: app_urls.split('\n').map((line) => line.trim()).filter(Boolean) }),
      }),
    onSuccess: (next, sent) => {
      queryClient.setQueryData(environmentQuery(team.id).queryKey, next)
      onSaved(sent)
      void queryClient.invalidateQueries({ queryKey: meQuery.queryKey })
      toast.success('Project settings saved')
    },
  })
  return (
    <Panel title={hasMore ? `Data in ${team.name}` : 'Data'}>
      <div className="max-w-lg">
        <Form onSubmit={() => save.mutate(changed)} error={save.error}>
          <UnsavedGuard when={isDirty} />
          <fieldset disabled={disabled} className="flex flex-col gap-4">
            <legend className="sr-only">Data</legend>
            <Field
              label="Time zone"
              name="timezone"
              hint="Days in charts begin at midnight in this zone. A change moves past events to other days in charts."
            >
              <Combobox
                aria-label="Time zone"
                searchPlaceholder="Search time zones"
                options={ZONES}
                value={values.timezone}
                onChange={(timezone) => edit({ timezone })}
                disabled={disabled}
              />
            </Field>
            <Field label="Weeks start on" name="week_start_day">
              <Select
                options={[
                  { value: '0', label: 'Sunday' },
                  { value: '1', label: 'Monday' },
                ]}
                value={values.week_start_day === 1 ? '1' : '0'}
                onChange={(day) => edit({ week_start_day: Number(day) })}
                disabled={disabled}
              />
            </Field>
            <Field label="Web addresses of your app" name="app_urls" hint="One per line, such as https://app.example.com.">
              <TextArea
                mono
                rows={3}
                value={values.app_urls}
                onChange={({ target }) => edit({ app_urls: target.value })}
                disabled={disabled}
              />
            </Field>
            <Switch
              label="Do not store IP addresses"
              hint="Applies to new events. Addresses that are already stored stay."
              checked={values.anonymize_ips}
              onChange={(anonymize_ips) => edit({ anonymize_ips })}
              disabled={disabled}
            />
            {!disabled && (
              <div>
                <Button type="submit" variant="primary" loading={save.isPending} disabled={!isDirty}>
                  Save changes
                </Button>
              </div>
            )}
          </fieldset>
        </Form>
      </div>
    </Panel>
  )
}

function DeletePanel() {
  const { project } = useCurrentProject()
  const [open, setOpen] = useState(false)
  const remove = useMutation({
    mutationFn: () => deleteProject(project.id),
    // A fresh start: nothing on screen or in memory may point to the project any more.
    onSuccess: () => window.location.assign('/'),
  })
  return (
    <Panel title="Delete project">
      <p className="mb-3 max-w-xl text-muted">
        Deletes {project.name} with all its events, people, recordings, dashboards and flags. Nobody can bring it back.
      </p>
      <Button variant="danger" onClick={() => setOpen(true)}>
        Delete project
      </Button>
      <ConfirmDialog
        open={open}
        onOpenChange={setOpen}
        title={`Delete ${project.name}?`}
        confirmLabel="Delete project"
        typeToConfirm={project.name}
        onConfirm={() => remove.mutate()}
        pending={remove.isPending}
        error={remove.error}
      >
        All data of this project is deleted for everyone. This cannot be undone.
      </ConfirmDialog>
    </Panel>
  )
}
