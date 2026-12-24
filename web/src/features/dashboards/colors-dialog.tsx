import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Plus, X } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { cachedAnswer, type QuerySpec } from '@/api/query'
import { environmentPath, request } from '@/api/request'
import { useTeamId } from '@/app/session'
import { breakdownLabel, type BreakdownValue } from '@/charts'
import { Button, IconButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import type { BreakdownFilter } from '@/components/series/breakdown'
import { EmptyState } from '@/components/states'
import { Switch } from '@/components/switch'
import { type BreakdownColor, findColor, fixedSlots, propertyKey, valueKey } from '@/features/insights/breakdown-colors'
import { breakdownIcons } from '@/features/insights/breakdown-icons'
import { ColorMenu } from '@/features/insights/color-menu'
import { type ColorTheme, deleteTheme, saveTheme, themesQuery, useOwnColors, WithTheme } from '@/features/insights/themes'

import type { Dashboard, DashboardChange, Tile } from './api'
import { innerQuery } from './names'

interface Found {
  value: string
  label: string
  filter: BreakdownFilter
  /** What it has without a fixed colour, on the first tile that shows it. */
  usual: number
}

interface Row {
  breakdown_value?: BreakdownValue
  label?: string
  order?: number
}

/** Every value of a breakdown that a tile shows now. */
function valuesOf(tiles: readonly Tile[], resultOf: (tile: Tile) => unknown, filterOf: (tile: Tile) => BreakdownFilter | undefined): Found[] {
  const found = new Map<string, Found>()
  for (const tile of tiles) {
    const filter = filterOf(tile)
    const result = resultOf(tile)
    const property = propertyKey(filter)
    if (!filter || property === null || !Array.isArray(result)) continue
    // A funnel has the steps of each value in a list of their own.
    const rows = (result as (Row | Row[])[]).map((row) => (Array.isArray(row) ? row[0] : row)).filter((row) => row !== undefined)
    const known = new Set<string>()
    for (const { breakdown_value: value, label } of rows) {
      const key = valueKey(value)
      if (key === null || known.has(key)) continue
      const usual = known.size
      known.add(key)
      const id = JSON.stringify([property, key])
      if (!found.has(id)) found.set(id, { value: key, label: property === 'cohort' ? (label ?? key) : breakdownLabel(value), filter, usual })
    }
  }
  return [...found.values()]
}

interface ColorsDialogProps {
  open: boolean
  onClose: () => void
  dashboard: Dashboard
  specs: ReadonlyMap<number, QuerySpec | null>
  pending: boolean
  error: Error | null
  onSave: (change: DashboardChange) => void
}

const USUAL = ''

/** The theme of a dashboard, and colours that stay with a value on all its tiles. */
export function ColorsDialog({ open, onClose, dashboard, specs, pending, error, onSave }: ColorsDialogProps) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const themes = useQuery({ ...themesQuery(teamId), enabled: open })
  const [theme, setTheme] = useState(dashboard.data_color_theme_id ?? null)
  const [colors, setColors] = useState<readonly BreakdownColor[]>(dashboard.breakdown_colors ?? [])
  const [editing, setEditing] = useState<ColorTheme | 'new' | null>(null)
  if (editing !== null) {
    return (
      <ThemeDialog
        theme={editing === 'new' ? null : editing}
        isUsual={editing !== 'new' && themes.data?.default_data_theme === editing.id}
        onClose={() => setEditing(null)}
        onSaved={(id) => {
          setTheme(id)
          setEditing(null)
        }}
      />
    )
  }
  const resultOf = (tile: Tile): unknown => {
    const spec = specs.get(tile.id)
    return (spec && cachedAnswer(client, teamId, spec)?.results) ?? tile.insight?.result
  }
  const filterOf = (tile: Tile) => {
    const spec = specs.get(tile.id)
    const own = tile.insight && (innerQuery(tile.insight.query).breakdownFilter as BreakdownFilter | undefined)
    return (spec?.filtersOverride?.breakdown_filter as BreakdownFilter | undefined) ?? own ?? undefined
  }
  const values = valuesOf(dashboard.tiles, resultOf, filterOf)
  const list = themes.data?.results ?? []
  const chosen = list.find(({ id }) => id === theme)
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title="Colours" description="For everybody who opens this dashboard.">
      <div className="flex flex-col gap-4">
        <div className="flex items-end gap-2">
          <div className="min-w-0 flex-1">
            <Field label="Theme">
              <Select
                value={chosen ? String(chosen.id) : USUAL}
                options={[{ value: USUAL, label: 'That of the project' }, ...list.map(({ id, name }) => ({ value: String(id), label: name }))]}
                onChange={(next) => setTheme(next === USUAL ? null : Number(next))}
              />
            </Field>
          </div>
          {chosen && !chosen.is_global && <Button onClick={() => setEditing(chosen)}>Edit theme</Button>}
          <Button onClick={() => setEditing('new')}>New theme</Button>
        </div>
        <section className="flex flex-col gap-2">
          <h3 className="font-medium">Values of breakdowns</h3>
          {values.length === 0 ? (
            <EmptyState title="Nothing to choose yet">An insight with a breakdown has values, and each can have a colour that is the same on all tiles.</EmptyState>
          ) : (
            <WithTheme id={theme} decides>
              <Values values={values} colors={colors} onChange={setColors} />
            </WithTheme>
          )}
        </section>
        {error && <p role="alert" className="text-danger">{error.message}</p>}
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={pending} onClick={() => onSave({ data_color_theme_id: theme, breakdown_colors: [...colors] })}>
            Save
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}

function Values({ values, colors, onChange }: { values: readonly Found[]; colors: readonly BreakdownColor[]; onChange: (colors: BreakdownColor[]) => void }) {
  const hasOwnTheme = useOwnColors() !== undefined
  return (
    <ul className="flex max-h-80 flex-col overflow-y-auto rounded-md border border-line">
      {values.map(({ value, label, filter, usual }) => {
        const property = propertyKey(filter)
        const before = findColor(colors, value, filter)
        const slot = fixedSlots([{ breakdown_value: value }], filter, colors, hasOwnTheme)?.[0] ?? usual
        return (
          <li key={JSON.stringify([property, value])} className="flex items-center gap-2 border-b border-line px-2 py-1 last:border-0">
            <ColorMenu
              name={label}
              slot={slot}
              usual={usual}
              onPick={(colorToken) => {
                const others = colors.filter((other) => other !== before)
                const next = { breakdownValue: value, breakdownType: filter.breakdown_type ?? 'event', ...(property !== null && { breakdownProperty: property }) }
                onChange(colorToken === undefined ? others : [...others, { ...next, colorToken, source: 'manual' }])
              }}
            />
            <span className="min-w-0 flex-1 truncate" title={label}>
              {breakdownIcons(filter)?.(value)}
              {label}
            </span>
            <span className="truncate text-xs text-muted">{property === 'cohort' ? 'Cohort' : String(filter.breakdowns?.map((one) => one.property).join(', ') ?? filter.breakdown)}</span>
          </li>
        )
      })}
    </ul>
  )
}

interface ThemeDialogProps {
  /** `null` for a new one. */
  theme: ColorTheme | null
  /** All charts of the project have it. */
  isUsual: boolean
  onClose: () => void
  /** `null`: it is deleted. */
  onSaved: (id: number | null) => void
}

function ThemeDialog({ theme, isUsual, onClose, onSaved }: ThemeDialogProps) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [colors, setColors] = useState(theme?.colors ?? ['#257de0', '#f47230', '#00b894'])
  const [forAll, setForAll] = useState(isUsual)
  const setUsual = (id: number | null) => request('PATCH', environmentPath(teamId), { body: { settings: { default_data_theme: id } } })
  const refresh = () => client.invalidateQueries({ queryKey: themesQuery(teamId).queryKey })
  const save = useMutation({
    mutationFn: async (name: string) => {
      const saved = await saveTheme(teamId, theme?.id ?? null, { name, colors })
      if (forAll !== isUsual) await setUsual(forAll ? saved.id : null)
      return saved.id
    },
    onSuccess: async (id) => {
      await refresh()
      onSaved(id)
    },
  })
  const remove = useMutation({
    mutationFn: async (id: number) => {
      if (isUsual) await setUsual(null)
      await deleteTheme(teamId, id)
    },
    onSuccess: async () => {
      await refresh()
      onSaved(null)
    },
  })
  return (
    <Dialog open onOpenChange={(next) => !next && onClose()} title={theme ? `Theme ${theme.name}` : 'New theme'} description="The first series gets the first colour, and so on.">
      <Form<{ name: string }> error={save.error ?? remove.error} onSubmit={({ name }) => save.mutate(name)}>
        <TextField label="Name" name="name" required maxLength={100} defaultValue={theme?.name ?? ''} />
        <div role="group" aria-label="Colours" className="flex flex-wrap items-center gap-2">
          {colors.map((color, index) => (
            <span key={index} className="flex items-center rounded-md border border-line pl-1">
              <input
                type="color"
                aria-label={`Colour ${index + 1}`}
                // The box of the browser knows no short form.
                value={color.length === 4 ? color.replace(/[\da-f]/gi, '$&$&') : color}
                onChange={(event) => setColors(colors.with(index, event.currentTarget.value))}
                className="size-7 cursor-pointer bg-transparent"
              />
              <IconButton size="sm" label={`Remove colour ${index + 1}`} icon={<X size={12} aria-hidden />} disabled={colors.length === 1} onClick={() => setColors(colors.toSpliced(index, 1))} />
            </span>
          ))}
          {colors.length < 24 && (
            <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => setColors([...colors, '#808080'])}>
              Add colour
            </Button>
          )}
        </div>
        <Switch label="Use it for all charts of the project" hint="Other dashboards and insights can still have their own." checked={forAll} onChange={setForAll} />
        <DialogActions>
          {theme && (
            <Button variant="danger" loading={remove.isPending} onClick={() => remove.mutate(theme.id)}>
              Delete
            </Button>
          )}
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={save.isPending}>
            Save theme
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
