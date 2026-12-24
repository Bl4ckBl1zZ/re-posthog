import { useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Button } from '@/components/button'
import { Combobox, MultiCombobox } from '@/components/combobox'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { meQuery } from '@/features/auth/api'
import { useEdits } from '@/lib/use-edits'

import { type EnvironmentSettings, updateProject } from './api'
import { AskDialog } from './ask-dialog'
import { EnvironmentSettingsPage } from './environment-page'
import { EnvironmentsPanel } from './environments-panel'
import { DroppedEvents, InternalUsers } from './internal-users'
import { isNameTaken, NAME_TAKEN } from './names'
import { Logo, PicturePicker } from './picture'
import { useEnvironmentSave } from './save'
import { Setting } from './setting'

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

const zoneName = (zone: string) => zone.replaceAll('_', ' ')
const ZONES = [
  ...new Set(['UTC', ...Intl.supportedValuesOf('timeZone').map((zone) => RENAMED[zone] ?? zone)]),
].map((zone) => ({ value: zone, label: zoneName(zone) }))

/** `GMT+1` as it is now. Empty for a zone that this browser does not know. */
function offsetOf(zone: string): string {
  try {
    const parts = new Intl.DateTimeFormat('en', { timeZone: zone, timeZoneName: 'shortOffset' }).formatToParts()
    return parts.find(({ type }) => type === 'timeZoneName')?.value ?? ''
  } catch {
    return ''
  }
}

/** The page "Customization": what the project is called and how it counts. */
export function ProjectPage() {
  return (
    <EnvironmentSettingsPage title="Customization">
      {(environment, disabled) => {
        const currency = environment.settings.base_currency
        return (
          <>
            <Setting id="display-name" description="Name this project, give it a logo, and label it, so that you can group and find it in your organisation.">
              <Details disabled={disabled} />
            </Setting>
            <Setting
              id="environments"
              description="Each has its own token, events, people and flags. Dashboards and insights are shared."
            >
              <EnvironmentsPanel disabled={disabled} />
            </Setting>
            <Setting
              id="date-and-time"
              description="The time zone and the first day of the week in which charts and dashboards count. Load insights again to see a change."
            >
              <DateAndTime environment={environment} disabled={disabled} />
            </Setting>
            <Setting
              id="internal-user-filtering"
              description="Add filters that fit the users whom you want to keep, for example “email does not contain yourcompany.com”. While the filter is on, insights leave out all events that do not fit every one of them."
            >
              <InternalUsers environment={environment} disabled={disabled} />
            </Setting>
            <Setting id="dropped-events" description="Events that are refused when they arrive. They are gone for good.">
              <DroppedEvents environment={environment} disabled={disabled} />
            </Setting>
            <Setting id="base-currency" description="The currency that sums of money are shown in.">
              <BaseCurrency saved={typeof currency === 'string' ? currency : 'USD'} disabled={disabled} />
            </Setting>
          </>
        )
      }}
    </EnvironmentSettingsPage>
  )
}

function Details({ disabled }: { disabled: boolean }) {
  const { project, organization } = useCurrentProject()
  const queryClient = useQueryClient()
  const { values, isDirty, edit, onSaved } = useEdits({ name: project.name })
  const refresh = () => queryClient.invalidateQueries({ queryKey: meQuery.queryKey })
  const save = useMutation({
    mutationFn: (values: { name: string }) => updateProject(project.id, values),
    onSuccess: async (_, sent) => {
      await refresh()
      onSaved(sent)
      toast.success('Project name saved')
    },
  })
  const tag = useMutation({
    mutationFn: (tags: string[]) => updateProject(project.id, { tags }),
    onSuccess: async () => {
      await refresh()
      toast.success('Project tags saved')
    },
    onError: (error) => toast.error('The tags were not saved', error.message),
  })
  const name = values.name.trim()
  const isTaken = name !== project.name && isNameTaken(name, organization.projects, project.id)
  const known = [...new Set(organization.projects.flatMap(({ tags = [] }) => tags))].sort((a, b) => a.localeCompare(b))
  const reason = name === '' ? 'Enter a name' : isTaken ? NAME_TAKEN : isDirty ? undefined : 'No changes to save'
  return (
    <div key={project.id} className="flex flex-wrap items-start gap-6">
      <PicturePicker
        of={{ kind: 'project', id: project.id }}
        shown={<Logo kind="project" id={project.id} name={project.name} picture={project.picture} size="xl" />}
        hasPicture={Boolean(project.picture)}
        noun="logo"
        disabled={disabled}
      />
      <div className="flex max-w-120 min-w-60 flex-1 flex-col gap-4">
        <Form onSubmit={() => save.mutate({ name })} error={save.error}>
          <UnsavedGuard when={isDirty} />
          <TextField
            label="Name"
            name="name"
            required
            maxLength={64}
            placeholder="Project name"
            value={values.name}
            onValueChange={(name) => edit({ name })}
            error={isTaken ? NAME_TAKEN : undefined}
            disabled={disabled}
          />
          {!disabled && (
            <div>
              <Button type="submit" variant="primary" loading={save.isPending} disabledReason={save.isPending ? undefined : reason}>
                Rename project
              </Button>
            </div>
          )}
        </Form>
        <Field label="Tags" hint="Projects with the same tag stand together in the list of projects.">
          <MultiCombobox
            aria-label="Tags"
            placeholder="Add a tag"
            allowCustom
            options={known.map((value) => ({ value, label: value }))}
            values={tag.isPending ? tag.variables : (project.tags ?? [])}
            onChange={(tags) => tag.mutate([...new Set(tags.map((text) => text.trim()).filter(Boolean))])}
            disabled={disabled}
          />
        </Field>
      </div>
    </div>
  )
}

const DAYS = [
  { value: '0', label: 'Sunday' },
  { value: '1', label: 'Monday' },
] as const

function DateAndTime({ environment, disabled }: { environment: EnvironmentSettings; disabled: boolean }) {
  const { save } = useEnvironmentSave()
  const [asked, setAsked] = useState<{ timezone: string } | { week_start_day: number } | null>(null)
  const close = () => setAsked(null)
  const now = environment.timezone
  const changeZone = (timezone: string) => {
    if (timezone === now) return
    // The days stay the same, so there is nothing to ask.
    if (offsetOf(timezone) !== '' && offsetOf(timezone) === offsetOf(now)) save.mutate({ timezone })
    else setAsked({ timezone })
  }
  const zone = asked && 'timezone' in asked ? asked.timezone : null
  const day = asked && 'week_start_day' in asked ? DAYS[asked.week_start_day === 1 ? 1 : 0].label : ''
  return (
    <div className="flex max-w-lg flex-col gap-4">
      <Field label="Time zone">
        <Combobox
          aria-label="Time zone"
          searchPlaceholder="Search time zones"
          options={ZONES}
          value={now}
          valueLabel={zoneName(now)}
          onChange={changeZone}
          disabled={disabled}
        />
      </Field>
      <Field label="Weeks start on">
        <Select
          options={DAYS}
          value={environment.week_start_day === 1 ? '1' : '0'}
          onChange={(next) => {
            if (Number(next) !== environment.week_start_day) setAsked({ week_start_day: Number(next) })
          }}
          disabled={disabled}
        />
      </Field>
      <AskDialog
        open={asked !== null}
        onClose={close}
        title={zone === null ? `Change the first day of the week to ${day}?` : `Change the time zone to ${zoneName(zone)}?`}
        confirmLabel={zone === null ? 'Change first day' : 'Change time zone'}
        onConfirm={() => {
          if (asked) save.mutate(asked)
          close()
        }}
      >
        {zone === null ? (
          'Charts by week are counted again, and their weeks change, also those in the past.'
        ) : (
          <>
            It is {offsetOf(zone)}, and the time zone now, <strong>{zoneName(now)}</strong>, is {offsetOf(now)}. Charts are counted
            again, and past events move to other days, weeks and months.
          </>
        )}
      </AskDialog>
    </div>
  )
}

const names = new Intl.DisplayNames('en', { type: 'currency' })
const CURRENCIES = Intl.supportedValuesOf('currency').map((value) => ({ value, label: `${value} – ${names.of(value) ?? value}` }))

function BaseCurrency({ saved, disabled }: { saved: string; disabled: boolean }) {
  const { save } = useEnvironmentSave()
  return (
    <div className="max-w-lg">
      <Combobox
        aria-label="Base currency"
        searchPlaceholder="Search currencies"
        options={CURRENCIES}
        value={saved}
        onChange={(base_currency) => {
          if (base_currency !== saved) save.mutate({ settings: { base_currency } })
        }}
        disabled={disabled}
      />
    </div>
  )
}
