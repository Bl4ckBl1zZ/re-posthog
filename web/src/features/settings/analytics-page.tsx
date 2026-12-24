import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Pencil, Plus, Trash2, X } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { RadioGroup } from '@/components/radio-group'
import { Select } from '@/components/select'
import { ErrorState, Skeleton } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { toast } from '@/components/toast'
import { type ColorTheme, deleteTheme, saveTheme, themesQuery } from '@/features/insights/themes'
import { formatDate, formatNumber } from '@/lib/format'

import { environmentQuery, updateEnvironment } from './api'
import { EnvironmentSettingsPage, SettingForm, SettingSwitch } from './environment-page'
import { PathRules } from './path-cleaning'
import { useEnvironmentSave } from './save'
import { Setting } from './setting'

const NAMES = 'person_display_name_properties'
const USUAL_NAMES = ['email', 'name', 'username']

const namesIn = (value: unknown) =>
  Array.isArray(value) ? value.filter((name): name is string => typeof name === 'string') : []

export function AnalyticsPage() {
  return (
    <EnvironmentSettingsPage title="Product analytics">
      {(environment, disabled) => (
        <>
          <Setting id="data-theme" description="The colours that charts have.">
            <Themes disabled={disabled} />
          </Setting>
          <Setting id="persons-on-events" description="What a filter on a property of a person means.">
            <PropertiesMode saved={environment.person_properties_current} />
          </Setting>
          <Setting id="person-display-name" description="The properties that a person is called by. The first one that they have counts, and without any it is a distinct ID.">
            <SettingForm
              saved={{ names: namesIn(environment.settings[NAMES]) }}
              toChange={({ names = [] }) => ({ settings: { [NAMES]: names.length > 0 ? names : null } })}
            >
              {({ names }, edit, isOff) => (
                <Field label="Properties for the name" name="settings" hint={`Without a choice these are ${USUAL_NAMES.join(', ')}.`}>
                  <MultiCombobox
                    aria-label="Properties for the name"
                    placeholder="email, name, username"
                    allowCustom
                    options={USUAL_NAMES.map((value) => ({ value, label: value }))}
                    values={names}
                    onChange={(next) => edit({ names: [...new Set(next.map((name) => name.trim()).filter(Boolean))] })}
                    disabled={isOff}
                  />
                </Field>
              )}
            </SettingForm>
          </Setting>
          <Setting id="path-cleaning" description="Rules that make one page out of addresses that differ only in an ID or a search, for paths and lists of pages.">
            <PathRules rules={environment.path_cleaning_filters} disabled={disabled} />
          </Setting>
          <Setting id="project-events-retention" description="How long events are kept, by the time of the event. This runs every day, but not while data is being moved from PostHog.">
            <EventsRetention saved={environment.event_retention_days ?? null} disabled={disabled} />
          </Setting>
          <Setting
            id="human-friendly-comparison-periods"
            description="When a chart is compared with the month or the year before, the days of the week fit each other: a year is 52 weeks, and a month is 4 weeks."
          >
            <SettingSwitch
              label="Compare with the same day of the week"
              checked={environment.settings.human_friendly_comparison_periods === true}
              toChange={(on) => ({ settings: { human_friendly_comparison_periods: on } })}
            />
          </Setting>
        </>
      )}
    </EnvironmentSettingsPage>
  )
}

const MODES = [
  {
    value: 'current',
    label: 'Use the properties that a person has now',
    hint: 'A filter such as plan = pro finds all events of people who are on it now. When a property changes, the numbers of past days change too.',
  },
  {
    value: 'event',
    label: 'Use the properties from the time of the event',
    hint: 'The filter finds the events that people sent while they were on the plan. This is the fastest, and past numbers stay as they are.',
  },
] as const

function PropertiesMode({ saved }: { saved: boolean }) {
  return (
    <SettingForm
      saved={{ mode: saved ? ('current' as const) : ('event' as 'current' | 'event') }}
      toChange={({ mode }) => (mode === undefined ? {} : { person_properties_current: mode === 'current' })}
    >
      {({ mode }, edit, isOff) => (
        <fieldset disabled={isOff}>
          <RadioGroup label="Person properties" name="person_properties_current" options={MODES} value={mode} onChange={(next) => !isOff && edit({ mode: next })} />
        </fieldset>
      )}
    </SettingForm>
  )
}

const USUAL = ''

/** The colours of this app, which are used without a theme of one's own. */
const OF_THIS_APP = Array.from({ length: 8 }, (_, index) => `var(--chart-${index + 1})`)

function Swatches({ colors }: { colors: readonly string[] }) {
  return (
    <span className="flex flex-wrap gap-1" aria-hidden>
      {colors.map((color, index) => (
        <span key={index} className="size-4 rounded-sm" style={{ background: color }} />
      ))}
    </span>
  )
}

function Themes({ disabled }: { disabled: boolean }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const { queryKey } = themesQuery(team.id)
  const themes = useQuery(themesQuery(team.id))
  const { save } = useEnvironmentSave({ message: 'Chart color theme saved' })
  const [editing, setEditing] = useState<ColorTheme | 'new' | null>(null)
  const [deleting, setDeleting] = useState<ColorTheme | null>(null)
  const refresh = () => client.invalidateQueries({ queryKey })
  const usual = themes.data?.default_data_theme ?? null
  const choose = (id: number | null) => save.mutate({ settings: { default_data_theme: id } }, { onSuccess: refresh })
  const remove = useMutation({
    mutationFn: async ({ id }: ColorTheme) => {
      if (id === usual) await updateEnvironment(team.id, { settings: { default_data_theme: null } })
      await deleteTheme(team.id, id)
    },
    onSuccess: async () => {
      await refresh()
      setDeleting(null)
      toast.success('Theme deleted')
    },
  })
  if (themes.error) return <ErrorState error={themes.error} onRetry={() => void themes.refetch()} />
  if (!themes.data) return <Skeleton className="h-8 w-60" />
  const list = themes.data.results
  const chosen = list.find(({ id }) => id === usual)
  const columns: Column<ColorTheme>[] = [
    { id: 'name', header: 'Name', cell: ({ name }) => <span className="font-medium">{name}</span>, sortValue: ({ name }) => name },
    { id: 'colors', header: 'Colors', belowOnPhone: true, cell: ({ colors }) => <Swatches colors={colors} /> },
    { id: 'kind', header: 'Official', belowOnPhone: true, cell: ({ is_global }) => (is_global ? 'Yes' : 'No') },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (theme) =>
        !disabled &&
        !theme.is_global && (
          <span className="inline-flex">
            <IconButton size="sm" label={`Edit ${theme.name}`} icon={<Pencil size={14} aria-hidden />} onClick={() => setEditing(theme)} />
            <IconButton
              size="sm"
              label={`Delete ${theme.name}`}
              icon={<Trash2 size={14} aria-hidden />}
              onClick={() => {
                remove.reset()
                setDeleting(theme)
              }}
            />
          </span>
        ),
    },
  ]
  return (
    <div className="flex max-w-3xl flex-col gap-4">
      <div className="max-w-lg">
        <Field label="Default chart color theme" hint="Dashboards and insights can have another one.">
          <Select
            options={[{ value: USUAL, label: 'Colours of this app' }, ...list.map(({ id, name }) => ({ value: String(id), label: name }))]}
            value={chosen ? String(chosen.id) : USUAL}
            onChange={(next) => choose(next === USUAL ? null : Number(next))}
            disabled={disabled}
          />
        </Field>
      </div>
      <Swatches colors={chosen?.colors ?? OF_THIS_APP} />
      {list.length > 0 && (
        <div className="rounded-md border border-line bg-surface">
          <DataTable label="Chart color themes" columns={columns} rows={list} rowKey={({ id }) => id} />
        </div>
      )}
      {!disabled && (
        <div>
          <Button icon={<Plus size={14} aria-hidden />} onClick={() => setEditing('new')}>
            Add theme
          </Button>
        </div>
      )}
      {editing !== null && (
        <ThemeDialog
          theme={editing === 'new' ? null : editing}
          teamId={team.id}
          onClose={() => setEditing(null)}
          onSaved={() => {
            void refresh()
            setEditing(null)
            toast.success('Theme saved')
          }}
        />
      )}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(open) => !open && setDeleting(null)}
        title={`Delete the theme ${deleting?.name ?? ''}?`}
        confirmLabel="Delete theme"
        onConfirm={() => deleting && remove.mutate(deleting)}
        pending={remove.isPending}
        error={remove.error}
      >
        Dashboards and insights with this theme go back to the default one.
      </ConfirmDialog>
    </div>
  )
}

function ThemeDialog({ theme, teamId, onClose, onSaved }: { theme: ColorTheme | null; teamId: number; onClose: () => void; onSaved: () => void }) {
  const [colors, setColors] = useState(theme?.colors ?? ['#257de0', '#f47230', '#00b894'])
  const save = useMutation({
    mutationFn: ({ name }: { name: string }) => saveTheme(teamId, theme?.id ?? null, { name, colors }),
    onSuccess: onSaved,
  })
  return (
    <Dialog
      open
      onOpenChange={(next) => !next && onClose()}
      title={theme ? 'Edit theme' : 'Add theme'}
      description="The first series gets the first colour, and so on."
    >
      <Form<{ name: string }> error={save.error} onSubmit={save.mutate}>
        <TextField label="Name" name="name" required maxLength={100} autoComplete="off" defaultValue={theme?.name ?? ''} />
        <div role="group" aria-label="Colors" className="flex flex-wrap items-center gap-2">
          {colors.map((color, index) => (
            <span key={index} className="flex items-center rounded-md border border-line pl-1">
              <input
                type="color"
                aria-label={`Color ${index + 1}`}
                // The box of the browser knows no short form.
                value={color.length === 4 ? color.replace(/[\da-f]/gi, '$&$&') : color}
                onChange={({ currentTarget }) => setColors(colors.with(index, currentTarget.value))}
                className="size-7 cursor-pointer bg-transparent"
              />
              <IconButton
                size="sm"
                label={`Remove color ${index + 1}`}
                icon={<X size={12} aria-hidden />}
                disabled={colors.length === 1}
                onClick={() => setColors(colors.toSpliced(index, 1))}
              />
            </span>
          ))}
          {colors.length < 24 && (
            <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => setColors([...colors, colors.at(-1) ?? '#808080'])}>
              Add color
            </Button>
          )}
        </div>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={save.isPending}>
            Save
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

const DAY = 86_400
const MAX_DAYS = 36_500

/** With a question, since a wrong number here deletes for good. */
function EventsRetention({ saved, disabled }: { saved: number | null; disabled: boolean }) {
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
    <div className="flex max-w-lg flex-col gap-4">
      <p>
        {saved === null
          ? 'Off. All events are kept.'
          : `On. Events are deleted when they are more than ${formatNumber(saved)} days old.`}
      </p>
      {!disabled && (
        <Form onSubmit={ask} error={isOpen ? null : save.error}>
          <TextField
            label="Delete events after, in days"
            name="event_retention_days"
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
              <Button loading={save.isPending && !isOpen} onClick={() => save.mutate(null)}>
                Keep all events
              </Button>
            )}
          </div>
        </Form>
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
          All events of {project.name} from before {asked.before} are deleted, and from then on every day those that are more than{' '}
          {formatNumber(asked.days)} days old. This can start within minutes and cannot be undone.
        </ConfirmDialog>
      )}
    </div>
  )
}
