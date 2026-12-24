import { Plus, Settings, Trash2, X } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import { Popover } from '@/components/popover'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { Tabs } from '@/components/tabs'
import { Drawing, NumberBox } from '@/features/insights/parts'

import { type Choice, isNumeric, isTime, parts, type Rows, toLabel, toNumber } from './chart-data'
import { BOX_PARTS, boxColumns, type BoxPart, GRADIENTS, heatColumns, pointColumns, settingOf } from './charts/data'
import { DECREASE, INCREASE } from './charts/MetricChart'
import { FEW } from './charts/ProportionBar'
import { typeName } from './grid'
import {
  type AxisSettings,
  type BoxSettings,
  bytecodeOf,
  type ChartLook,
  colorLook,
  type ColumnSettings,
  type Condition,
  CONDITIONS,
  type Formatting,
  type HeatSettings,
  isSmooth,
  legendPlace,
  type MetricSettings,
  PALETTE,
  pieOf,
  type PieSettings,
  record,
  records,
  type Rule,
  type ScatterSettings,
  settingsOf,
  type StoredGoal,
  type TableLook,
  tidy,
  type ValueLook,
  valueKey,
} from './looks'
import type { ChartSettings, Display, StoredLooks } from './node'

const COLORS = ['Blue', 'Orange', 'Teal', 'Yellow', 'Pink', 'Green', 'Purple', 'Red']
/** Soft ones, behind text. */
const CELL_COLORS = { Red: '#ffadad', Orange: '#ffd6a5', Yellow: '#fdffb6', Green: '#c1fba4', Blue: '#a0c4ff', Purple: '#bdb2ff' }

const KINDS = [
  { value: 'auto', label: 'Auto' },
  { value: 'line', label: 'Line' },
  { value: 'bar', label: 'Bar' },
  { value: 'area', label: 'Area' },
] as const
const SIDES = [
  { value: 'left', label: 'Left' },
  { value: 'right', label: 'Right' },
] as const
const STYLES = [
  { value: 'none', label: 'None' },
  { value: 'number', label: 'Number' },
  { value: 'short', label: 'Short Number' },
  { value: 'percent', label: 'Percentage' },
] as const

const dot = (color: string) => <span aria-hidden className="size-3.5 shrink-0 rounded-full" style={{ background: color }} />

function cssOf(color: string | undefined, automatic: string): string {
  const look = colorLook(color)
  return look.color ?? (look.slot !== undefined ? `var(--chart-${(look.slot % COLORS.length) + 1})` : automatic)
}

interface ColorMenuProps {
  label: string
  value: string | undefined
  /** What it is without a choice. Without it, a colour has to be chosen. */
  automatic?: string
  colors: readonly (readonly [name: string, color: string])[]
  onChange: (color: string | undefined) => void
}

function ColorMenu({ label, value, automatic, colors, onChange }: ColorMenuProps) {
  const own = colorLook(value).color
  return (
    <span className="flex items-center gap-1">
      <Menu trigger={<Button size="sm" variant="ghost" aria-label={label} icon={dot(cssOf(value, automatic ?? 'transparent'))} />}>
        {automatic !== undefined && (
          <MenuItem icon={dot(automatic)} onSelect={() => onChange(undefined)}>
            Automatic
          </MenuItem>
        )}
        {colors.map(([name, color]) => (
          <MenuItem key={name} icon={dot(cssOf(color, color))} onSelect={() => onChange(color)}>
            {name}
          </MenuItem>
        ))}
      </Menu>
      <input
        type="color"
        aria-label={`${label}, any other`}
        className="h-6 w-7 cursor-pointer rounded-sm border border-line bg-surface p-0.5"
        value={/^#[0-9a-f]{6}$/i.test(own ?? value ?? '') ? (own ?? value) : '#808080'}
        onChange={({ currentTarget }) => onChange(currentTarget.value)}
      />
    </span>
  )
}

const SERIES_COLORS = PALETTE.map((color, index) => [COLORS[index]!, color] as const)

/** How numbers are written. */
function Format({ name, value, onChange }: { name: string; value: Formatting; onChange: (value: Formatting) => void }) {
  const change = (next: Partial<Formatting>) => onChange({ ...value, ...next })
  return (
    <>
      <Row label="Style">
        <Select aria-label={`Style of ${name}`} options={STYLES} value={value.style ?? 'none'} onChange={(style) => change({ style: style === 'none' ? undefined : style })} />
      </Row>
      <Row label="Prefix">
        <Input aria-label={`Prefix of ${name}`} placeholder="$" value={value.prefix ?? ''} onValueChange={(prefix) => change({ prefix: prefix || undefined })} />
      </Row>
      <Row label="Suffix">
        <Input aria-label={`Suffix of ${name}`} placeholder="USD" value={value.suffix ?? ''} onValueChange={(suffix) => change({ suffix: suffix || undefined })} />
      </Row>
      <Row label="Decimal places">
        <NumberBox label={`Decimal places of ${name}`} optional min={0} max={10} value={value.decimalPlaces} onChange={(decimalPlaces) => change({ decimalPlaces })} />
      </Row>
    </>
  )
}

/** A name with its control below it. */
function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-1">
      <span aria-hidden className="font-medium">
        {label}
      </span>
      {children}
    </div>
  )
}

/** Settings of one column, which are seldom needed. */
function Folded({ title, tag, children, isOpen = false }: { title: ReactNode; tag?: string | undefined; children: ReactNode; isOpen?: boolean }) {
  return (
    <details open={isOpen} className="rounded-md border border-line">
      <summary className="flex cursor-pointer items-center gap-2 px-2.5 py-1.5 font-medium">
        <span className="min-w-0 flex-1 truncate">{title}</span>
        {tag && <span className="shrink-0 rounded-sm bg-sunken px-1 text-xs font-normal text-muted">{tag}</span>}
      </summary>
      <div className="flex flex-col gap-3 border-t border-line p-2.5">{children}</div>
    </details>
  )
}

type Drawn = Exclude<Display, 'Auto'>

interface SettingsBarProps {
  data: Rows
  choice: Choice
  display: Drawn
  chart: ChartSettings
  looks: StoredLooks
  onChange: (chart: ChartSettings) => void
  wrap: boolean
  onWrap: (wrap: boolean) => void
}

const NONE = ''

/** What can be chosen for the visualization, beside it. */
export function SettingsBar(props: SettingsBarProps) {
  const { display } = props
  const [tab, setTab] = useState<'series' | 'rules' | 'display'>('series')
  const isTable = display === 'ActionsTable'
  const hasDisplay = !isTable && display !== 'BoldNumber' && display !== 'TwoDimensionalHeatmap'
  const tabs = [
    { value: 'series' as const, label: 'Series', content: <SeriesTab {...props} /> },
    ...(isTable ? [{ value: 'rules' as const, label: 'Conditional formatting', content: <RulesTab {...props} /> }] : []),
    ...(hasDisplay ? [{ value: 'display' as const, label: 'Display', content: <DisplayTab {...props} /> }] : []),
  ]
  return (
    <aside aria-label="Visualization settings" className="flex w-72 shrink-0 flex-col overflow-y-auto border-r border-line px-3 pb-4 max-md:h-72 max-md:w-full max-md:border-r-0 max-md:border-b">
      <Tabs label="Visualization settings" tabs={tabs} value={tabs.some(({ value }) => value === tab) ? tab : 'series'} onChange={setTab} />
    </aside>
  )
}

interface ColumnSelectProps {
  label: string
  data: Rows
  value: string | null
  onChange: (name: string | null) => void
  numbersOnly?: boolean
  optional?: boolean
}

function ColumnSelect({ label, data, value, onChange, numbersOnly = false, optional = false }: ColumnSelectProps) {
  const names = [...new Set(data.columns)].filter((name) => !numbersOnly || isNumeric(data.types[data.columns.indexOf(name)]))
  const options = names.map((name) => ({ value: name, label: name, description: typeName(data.types[data.columns.indexOf(name)] ?? '') }))
  return (
    <Row label={label}>
      <Select
        aria-label={label}
        placeholder={numbersOnly ? 'Select a numeric column' : 'Select a column'}
        options={[...(optional ? [{ value: NONE, label: 'None' }] : []), ...options]}
        {...((value !== null || optional) && { value: value ?? NONE })}
        onChange={(next) => onChange(next === NONE ? null : next)}
      />
    </Row>
  )
}

/** Which columns are drawn. */
function SeriesTab(props: SettingsBarProps) {
  const { data, choice, display, chart, looks, onChange, wrap, onWrap } = props
  const change = (next: Partial<ChartLook>) => onChange({ ...chart, look: tidy({ ...looks.look, ...next }) ?? {} })
  if (display === 'ActionsTable') {
    const { table } = looks
    const setTable = (next: TableLook) => onChange({ ...chart, table: next })
    return (
      <div className="flex flex-col gap-3">
        <Switch label="Transpose results" hint="Rotate the table so rows become columns and columns become rows." checked={table.transpose === true} onChange={(on) => setTable({ ...table, transpose: on || undefined })} />
        <Switch label="Wrap text" hint="Wrap long text onto several lines. This setting isn't saved." checked={wrap} onChange={onWrap} />
        <Row label="Columns">
          <TableColumns data={data} look={table} onChange={setTable} />
        </Row>
      </div>
    )
  }
  if (display === 'TwoDimensionalHeatmap') return <HeatTab data={data} settings={settingOf<HeatSettings>(looks.look, 'heatmap')} onChange={(heatmap) => change({ heatmap })} />
  if (display === 'BoxPlot') {
    const settings = settingOf<BoxSettings>(looks.look, 'boxPlot')
    const picked = boxColumns(data, settings)
    // `null` is kept: it says that there is none, also where a column has the usual name.
    const set = (next: BoxSettings) => change({ boxPlot: { ...settings, ...next } })
    return (
      <div className="flex flex-col gap-3">
        <ColumnSelect label="X-axis" data={data} optional value={picked.x} onChange={(xAxisColumn) => set({ xAxisColumn })} />
        <ColumnSelect label="Series" data={data} optional value={picked.series} onChange={(seriesColumn) => set({ seriesColumn })} />
        {BOX_PARTS.map((part) => (
          <ColumnSelect key={part} label={BOX_NAMES[part]} data={data} numbersOnly value={picked[part]} onChange={(name) => set({ [`${part}Column`]: name })} />
        ))}
      </div>
    )
  }
  const isPart = PARTS.includes(display)
  const isPoints = display === 'ScatterPlot'
  const isSingle = display === 'BoldNumber' || display === 'Metric'
  const { x, y, breakdown } = isPoints ? pointColumns(data, choice) : choice
  const setY = (next: string[]) => onChange({ ...chart, y: next })
  const numbers = [...new Set(data.columns)].filter((name) => isNumeric(data.types[data.columns.indexOf(name)]))
  const free = numbers.filter((name) => !y.includes(name) && name !== x)
  const others = data.columns.filter((name) => name !== x && !y.includes(name))
  const canSplit = !isPart && !isPoints && !isSingle && display !== 'ActionsBarValue' && x !== null && others.length > 0
  return (
    <div className="flex flex-col gap-4">
      {display !== 'BoldNumber' && !(isPart && y.length > 1) && (
        <ColumnSelect label={isPart ? 'Label' : 'X-axis'} data={data} numbersOnly={isPoints} value={x} onChange={(name) => name !== null && onChange({ ...chart, x: name })} />
      )}
      {canSplit &&
        (breakdown === null ? (
          <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => onChange({ ...chart, breakdown: others[0]! })}>
            Add series breakdown
          </Button>
        ) : (
          <div className="flex flex-col gap-2">
            <div className="flex items-end gap-1">
              <div className="min-w-0 flex-1">
                <ColumnSelect label="Series breakdown" data={{ ...data, columns: others, types: others.map((name) => data.types[data.columns.indexOf(name)] ?? '') }} value={breakdown} onChange={(name) => name !== null && onChange({ ...chart, breakdown: name })} />
              </div>
              <IconButton label="Delete series breakdown" icon={<X size={14} aria-hidden />} onClick={() => onChange({ ...chart, breakdown: null })} />
            </div>
            <BreakdownValues {...props} />
          </div>
        ))}
      <Row label={isPart ? (y.length > 1 ? 'Values' : 'Value') : 'Y-axis'}>
        {(isSingle ? y.slice(0, 1) : y).map((name, index) => (
          <div key={name} className="flex flex-col gap-1">
            <div className="flex items-center gap-1">
              <div className="min-w-0 flex-1">
                <Select aria-label={`Y-series ${index + 1}`} options={[name, ...free].map((one) => ({ value: one, label: one }))} value={name} onChange={(next) => setY(y.with(index, next))} />
              </div>
              {!isSingle && y.length > 1 && <IconButton label={`Delete Y-series ${name}`} icon={<X size={14} aria-hidden />} onClick={() => setY(y.toSpliced(index, 1))} />}
            </div>
            <ColumnLooks {...props} name={name} index={index} count={y.length} />
          </div>
        ))}
        {!isSingle && free.length > 0 && (
          <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => setY([...y, free[0]!])}>
            {isPart ? 'Add value' : 'Add Y-series'}
          </Button>
        )}
      </Row>
    </div>
  )
}

const PARTS: Drawn[] = ['ActionsPie', 'ActionsDonut', 'ActionsProportionBar']
const BOX_NAMES: Record<BoxPart, string> = { min: 'Min', p25: '25th percentile', median: 'Median', mean: 'Mean', p75: '75th percentile', max: 'Max' }
const AXES: Drawn[] = ['ActionsLineGraph', 'ActionsAreaGraph', 'ActionsBar', 'ActionsStackedBar']

/** How one column of numbers is written and drawn. */
function ColumnLooks({ choice, display, chart, looks, onChange, name, index, count }: SettingsBarProps & { name: string; index: number; count: number }) {
  const settings = record<ColumnSettings>(looks.columns[name])
  const own = record<NonNullable<ColumnSettings['display']>>(settings.display)
  const set = (next: ColumnSettings) => onChange({ ...chart, columns: { ...looks.columns, [name]: tidy(next) } })
  const setDisplay = (next: Partial<typeof own>) => set({ ...settings, display: { ...own, ...next } })
  const hasAxes = AXES.includes(display)
  const isPercent = record<Formatting>(settings.formatting).style === 'percent'
  const isOnePart = PARTS.includes(display) && count === 1
  return (
    <Folded title="Format and display">
      <Format name={name} value={record<Formatting>(settings.formatting)} onChange={(formatting) => set({ ...settings, formatting })} />
      {display !== 'BoldNumber' && display !== 'Metric' && !isOnePart && (
        <>
          {choice.breakdown === null && (
            <Row label="Color">
              <ColorMenu
                label={`Color of ${name}`}
                value={typeof own.color === 'string' ? own.color : undefined}
                automatic={`var(--chart-${(index % COLORS.length) + 1})`}
                colors={SERIES_COLORS}
                onChange={(color) => setDisplay({ color })}
              />
            </Row>
          )}
          <Row label="Label">
            <Input aria-label={`Label of ${name}`} placeholder={name} value={own.label ?? ''} onValueChange={(label) => setDisplay({ label: label || undefined })} />
          </Row>
        </>
      )}
      {hasAxes && (
        <>
          {choice.breakdown === null && <Switch label="Trend line" checked={own.trendLine === true} onChange={(on) => setDisplay({ trendLine: on || undefined })} />}
          <Switch
            label="Exclude from total row"
            {...(looks.look.showTotalRow === false ? { hint: 'Turn on "Show total row" to use this' } : isPercent ? { hint: 'Percent columns are always left out of the total row' } : display === 'ActionsStackedBar' ? { hint: 'A bar still stacks with the other bars. Set the display type to line to draw it over the stack.' } : {})}
            disabled={looks.look.showTotalRow === false || isPercent}
            checked={own.excludeFromTotal === true || isPercent}
            onChange={(on) => setDisplay({ excludeFromTotal: on || undefined })}
          />
          <Row label="Y-axis position">
            <Select aria-label={`Y-axis position of ${name}`} options={SIDES} value={own.yAxisPosition ?? 'left'} onChange={(side) => setDisplay({ yAxisPosition: side === 'left' ? undefined : side })} />
          </Row>
          <Row label="Display type">
            <Select aria-label={`Display type of ${name}`} options={KINDS} value={own.displayType ?? 'auto'} onChange={(kind) => setDisplay({ displayType: kind === 'auto' ? undefined : kind })} />
          </Row>
          {choice.breakdown === null && (
            <Row label="Values on series">
              <Select
                aria-label={`Values on series of ${name}`}
                options={[{ value: 'auto', label: 'Auto' }, { value: 'show', label: 'Show' }, { value: 'hide', label: 'Hide' }]}
                value={own.valueLabels ?? 'auto'}
                onChange={(valueLabels) => setDisplay({ valueLabels: valueLabels === 'auto' ? undefined : valueLabels })}
              />
            </Row>
          )}
        </>
      )}
    </Folded>
  )
}

/** More values than this are found with a filter, and not in a list. */
const MOST = 25

/** Colours and names of the values that split the numbers. */
function BreakdownValues({ data, choice, chart, looks, onChange }: SettingsBarProps) {
  const { breakdown } = choice
  if (breakdown === null) return null
  const at = data.columns.indexOf(breakdown)
  const values = [...new Map(data.rows.map((row) => [valueKey(row[at]), toLabel(row[at])]))]
  const byValue = record<Record<string, ValueLook>>(looks.look.resultCustomizations)
  const set = (key: string, next: Partial<ValueLook>) => {
    const { assignmentBy: _by, ...one } = { ...byValue[key], ...next }
    const kept = tidy(one)
    onChange({ ...chart, look: tidy({ ...looks.look, resultCustomizations: { ...byValue, [key]: kept && { assignmentBy: 'value', ...kept } } }) ?? {} })
  }
  return (
    <Folded title="Colors and names" tag={String(values.length)}>
      {values.slice(0, MOST).map(([key, label], index) => (
        <div key={key} className="flex items-center gap-1">
          <ColorMenu
            label={`Color of ${label}`}
            value={byValue[key]?.customColor ?? byValue[key]?.color}
            automatic={`var(--chart-${(index % COLORS.length) + 1})`}
            colors={SERIES_COLORS}
            onChange={(customColor) => set(key, { customColor, color: undefined })}
          />
          <Input aria-label={`Label of ${label}`} placeholder={label} value={byValue[key]?.label ?? ''} onValueChange={(text) => set(key, { label: text || undefined })} />
        </div>
      ))}
      {values.length > MOST && <p className="text-xs text-muted">Only the first {MOST} values can be changed here.</p>}
    </Folded>
  )
}

const titleOf = (name: string) => `${name[0]!.toUpperCase()}${name.slice(1)}`

function HeatTab({ data, settings, onChange }: { data: Rows; settings: HeatSettings; onChange: (settings: HeatSettings) => void }) {
  const picked = heatColumns(data, settings)
  const change = (next: HeatSettings) => onChange({ ...settings, ...next })
  const text = (label: string, key: 'xAxisLabel' | 'yAxisLabel' | 'nullLabel' | 'nullValue', placeholder: string) => (
    <Row label={label}>
      <Input aria-label={label} placeholder={placeholder} value={settings[key] ?? ''} onValueChange={(value) => change({ [key]: value || undefined })} />
    </Row>
  )
  const stops = (settings.gradient ?? []).toSorted((a, b) => a.value - b.value)
  const setStops = (gradient: typeof stops) => change({ gradient: gradient.length > 0 ? gradient : undefined, gradientPreset: undefined })
  const at = picked.value === null ? -1 : data.columns.indexOf(picked.value)
  const numbers = data.rows.map((row) => Number(row[at])).filter(Number.isFinite)
  const [least, most] = [numbers.reduce((a, b) => Math.min(a, b), Infinity), numbers.reduce((a, b) => Math.max(a, b), -Infinity)]
  return (
    <div className="flex flex-col gap-3">
      <ColumnSelect label="X-axis" data={data} value={picked.x} onChange={(name) => change({ xAxisColumn: name ?? undefined })} />
      <Row label="X-axis order">
        <Select
          aria-label="X-axis order"
          options={[{ value: 'query', label: 'Query order' }, { value: 'asc', label: 'Ascending' }, { value: 'desc', label: 'Descending' }]}
          value={settings.xAxisSortOrder ?? 'query'}
          onChange={(order) => change({ xAxisSortOrder: order === 'asc' || order === 'desc' ? order : undefined })}
        />
      </Row>
      {text('X-axis label', 'xAxisLabel', picked.x ?? 'X-axis label')}
      <ColumnSelect label="Y-axis" data={data} value={picked.y} onChange={(name) => change({ yAxisColumn: name ?? undefined })} />
      {text('Y-axis label', 'yAxisLabel', picked.y ?? 'Y-axis label')}
      <ColumnSelect label="Value" data={data} numbersOnly value={picked.value} onChange={(name) => change({ valueColumn: name ?? undefined })} />
      {text('Label for null', 'nullLabel', 'null')}
      {text('Value for null', 'nullValue', 'Blank')}
      <Row label="Gradient preset">
        <Select
          aria-label="Gradient preset"
          options={[{ value: 'custom', label: 'Custom' }, ...Object.keys(GRADIENTS).map((name) => ({ value: name, label: titleOf(name) }))]}
          value={settings.gradientPreset && Object.hasOwn(GRADIENTS, settings.gradientPreset) ? settings.gradientPreset : 'custom'}
          onChange={(name) => {
            const colors = GRADIENTS[name]
            if (!colors) change({ gradientPreset: undefined })
            else if (Number.isFinite(least)) change({ gradientPreset: name, gradient: colors.map((color, index) => ({ color, value: least + (index / (colors.length - 1)) * (most - least) })) })
          }}
        />
      </Row>
      <Switch label="Scale gradient to data range" checked={settings.gradientScaleMode === 'relative'} onChange={(on) => change({ gradientScaleMode: on ? 'relative' : undefined })} />
      <Row label="Gradient">
        {stops.map((stop, index) => (
          <div key={index} className="flex items-center gap-1">
            <ColorInput label={`Color of stop ${index + 1}`} value={stop.color} onChange={(color) => setStops(stops.with(index, { ...stop, color }))} />
            <NumberBox label={`Value of stop ${index + 1}`} whole={false} value={stop.value} onChange={(value) => value !== undefined && setStops(stops.with(index, { ...stop, value }))} />
            <IconButton label={`Remove gradient stop ${index + 1}`} icon={<X size={14} aria-hidden />} onClick={() => setStops(stops.toSpliced(index, 1))} />
          </div>
        ))}
        <Button
          size="sm"
          variant="ghost"
          icon={<Plus size={14} aria-hidden />}
          onClick={() => {
            const last = stops.at(-1)
            if (last) setStops([...stops, { value: last.value + 1, color: last.color }])
            else setStops([{ value: Number.isFinite(least) ? least : 0, color: '#E2E8F0' }, { value: Number.isFinite(most) ? most : 1, color: '#2563EB' }])
          }}
        >
          Add stop
        </Button>
      </Row>
    </div>
  )
}

function ColorInput({ label, value, onChange }: { label: string; value: string; onChange: (color: string) => void }) {
  return <input type="color" aria-label={label} className="h-7 w-9 shrink-0 cursor-pointer rounded-sm border border-line bg-surface p-0.5" value={/^#[0-9a-f]{6}$/i.test(value) ? value.toLowerCase() : '#808080'} onChange={({ currentTarget }) => onChange(currentTarget.value)} />
}

/** Legend, axes and lines of a chart. */
function DisplayTab({ data, choice, display, chart, looks, onChange }: SettingsBarProps) {
  const { look } = looks
  const change = (next: Partial<ChartLook>) => onChange({ ...chart, look: tidy({ ...look, ...next }) ?? {} })
  const isPart = PARTS.includes(display)
  const hasAxes = AXES.includes(display)
  const y = choice.y
  if (display === 'Metric') return <MetricTab settings={settingOf<MetricSettings>(look, 'metric')} onChange={(metric) => change({ metric })} />
  const isPie = display === 'ActionsPie' || display === 'ActionsDonut'
  const isPoints = display === 'ScatterPlot'
  const isFlat = display === 'ActionsBarValue'
  const isBox = display === 'BoxPlot'
  const isLine = display === 'ActionsLineGraph' || display === 'ActionsAreaGraph'
  const isBar = display === 'ActionsBar' || display === 'ActionsStackedBar'
  const hasTimes = isOverTime(data, choice)
  const pie = settingOf<PieSettings>(look, 'pie')
  const scatter = settingOf<ScatterSettings>(look, 'scatter')
  const box = settingOf<BoxSettings>(look, 'boxPlot')
  const sides = hasAxes
    ? [{ key: 'leftYAxisSettings' as const, title: 'Left Y-axis' }, { key: 'rightYAxisSettings' as const, title: 'Right Y-axis' }]
    : isPoints || isBox || isFlat
      ? [{ key: 'leftYAxisSettings' as const, title: isFlat ? 'X-axis' : 'Y-axis' }]
      : []
  // The names of horizontal bars are at the left.
  const across = isFlat ? 'Y-axis' : 'X-axis'
  const share = pieOf(look, !isPie)
  const hasLegend = look.showLegend ?? (display === 'ActionsProportionBar' && parts(data, choice, { ...looks, kind: 'bar' }).filter(({ count }) => count > 0).length <= FEW)
  const hasValues = (hasAxes || isFlat) && look.showValuesOnSeries === true
  const goals = records<StoredGoal>(look.goalLines)
  return (
    <div className="flex flex-col gap-3">
      <Folded title="General" isOpen>
        {(hasAxes || isFlat) && <Switch label="Show values on series" checked={hasValues} onChange={(on) => change({ showValuesOnSeries: on || undefined })} />}
        {hasValues && (
          <>
            {!isLine && (
              <Choices label="Value position" options={[{ value: 'end', label: 'At the end' }, { value: 'center', label: 'Inside' }]} value={look.valueLabelPosition ?? 'end'} onChange={(valueLabelPosition) => change({ valueLabelPosition })} />
            )}
            <Row label="Value text color">
              <ColorMenu label="Value text color" value={look.valueLabelColor} automatic={look.valueLabelBackground === false ? 'var(--color-text)' : 'var(--color-surface)'} colors={SERIES_COLORS} onChange={(valueLabelColor) => change({ valueLabelColor })} />
            </Row>
            {look.valueLabelBackground !== false && (
              <Row label="Value background color">
                <ColorMenu label="Value background color" value={look.valueLabelBackgroundColor} automatic="var(--chart-1)" colors={SERIES_COLORS} onChange={(valueLabelBackgroundColor) => change({ valueLabelBackgroundColor })} />
              </Row>
            )}
            <Switch label="Value background" checked={look.valueLabelBackground !== false} onChange={(valueLabelBackground) => change({ valueLabelBackground })} />
            <NumberChoices label="Value font size" options={SIZES} value={look.valueLabelFontSize ?? 12} onChange={(valueLabelFontSize) => change({ valueLabelFontSize })} />
            <NumberChoices label="Value rotation" options={ROTATIONS} value={look.valueLabelRotation ?? 0} onChange={(valueLabelRotation) => change({ valueLabelRotation })} />
          </>
        )}
        {(isFlat || display === 'ActionsBar') && y.length === 1 && choice.breakdown === null && !hasTimes && (
          <Switch label="Color bars by category" checked={look.colorBarsByCategory === true} onChange={(on) => change({ colorBarsByCategory: on || undefined })} />
        )}
        {display === 'ActionsStackedBar' && <Switch label="Show as % of total" checked={look.stackBars100 === true} onChange={(on) => change({ stackBars100: on || undefined })} />}
        {isPie && (
          <>
            <Choices label="Show on slices" options={[{ value: 'labels', label: 'Labels' }, { value: 'values', label: 'Values' }, { value: 'none', label: 'Nothing' }]} value={share.sliceContent} onChange={(sliceContent) => change({ pie: { ...pie, sliceContent } })} />
            <Choices label="Show values as" options={[{ value: 'absolute', label: 'Absolute' }, { value: 'percentage', label: 'Percentage' }]} value={share.valueDisplay} onChange={(valueDisplay) => change({ pie: { ...pie, valueDisplay } })} />
          </>
        )}
        {isPart && <Switch label="Show total" checked={share.showTotal} onChange={(showTotal) => change({ pie: { ...pie, showTotal } })} />}
        {hasAxes && (
          <>
            <Switch label="Show total row" checked={look.showTotalRow !== false} onChange={(showTotalRow) => change({ showTotalRow })} />
            <Switch label="Show nulls as zero" checked={look.showNullsAsZero === true} onChange={(on) => change({ showNullsAsZero: on || undefined })} />
          </>
        )}
        {(isBar || isFlat) && <NumberChoices label="Bar spacing" options={GAPS} value={look.barGap ?? 0.2} onChange={(barGap) => change({ barGap })} />}
        <Switch label="Show legend" checked={hasLegend} onChange={(showLegend) => change({ showLegend })} />
        {hasLegend && <Drawing filter={{ ...look, showLegend: true, legendPosition: look.legendPosition ?? legendPlace(display) }} hasLines={false} onChange={change} />}
        {isBox && (
          <Switch
            label="Exclude outliers"
            hint="When on, whiskers stop at 1.5 times the interquartile range. When off, the Y-axis stretches to show every value."
            checked={box.excludeOutliers !== false}
            onChange={(on) => change({ boxPlot: { ...box, excludeOutliers: on ? undefined : false } })}
          />
        )}
        {hasAxes && (
          <Row label="Annotations">
            <Select
              aria-label="Annotations"
              options={LEVELS}
              disabled={!hasTimes}
              value={hasTimes && look.showAnnotations === true ? (LEVELS.find(({ value }) => value === look.annotationsScope)?.value ?? 'all') : 'none'}
              onChange={(level) => change({ showAnnotations: level !== 'none' || undefined, annotationsScope: level === 'all' || level === 'none' ? undefined : level })}
            />
            {!hasTimes && <span className="text-xs text-muted">Annotations need a Date or DateTime column on the X-axis</span>}
          </Row>
        )}
      </Folded>
      {(hasAxes || sides.length > 0) && (
        <Folded title={across}>
          <Row label="Label">
            <Input aria-label={`Label of the ${across}`} placeholder="None" value={look.xAxisLabel ?? ''} onValueChange={(xAxisLabel) => change({ xAxisLabel: xAxisLabel || undefined })} />
          </Row>
          {isPoints ? (
            <>
              <Choices label="Scale of the X-axis" name="Scale" options={SCALES} value={scatter.xScale ?? 'linear'} onChange={(xScale) => change({ scatter: { ...scatter, xScale: xScale === 'linear' ? undefined : xScale } })} />
              <Switch label="Begin at zero" checked={scatter.xStartAtZero === true} onChange={(on) => change({ scatter: { ...scatter, xStartAtZero: on || undefined } })} />
            </>
          ) : (
            <>
              {(hasAxes || isFlat) && hasTimes && (
                <Row label="Date format">
                  <Input aria-label="Date format" title="For example, YYYY-MM-DD, MMM YYYY, or DD/MM/YYYY." placeholder="Automatic" value={look.xAxisDateFormat ?? ''} onValueChange={(xAxisDateFormat) => change({ xAxisDateFormat: xAxisDateFormat || undefined })} />
                </Row>
              )}
              {hasAxes && (
                <Choices
                  label="Tick label rotation"
                  options={[{ value: 'auto', label: 'Automatic' }, ...ROTATIONS.map(({ value, label }) => ({ value: String(value), label }))]}
                  value={look.xAxisTickRotation === undefined ? 'auto' : String(look.xAxisTickRotation)}
                  onChange={(turn) => change({ xAxisTickRotation: turn === 'auto' ? undefined : Number(turn) })}
                />
              )}
            </>
          )}
          <Switch label="Show tick labels" checked={look.showXAxisTicks !== false} onChange={(on) => change({ showXAxisTicks: on ? undefined : false })} />
          {!isPoints && <Switch label="Show border" checked={look.showXAxisBorder !== false} onChange={(on) => change({ showXAxisBorder: on ? undefined : false })} />}
        </Folded>
      )}
      {sides.map(({ key, title }) => {
        const axis = record<AxisSettings>(look[key])
        const set = (next: Partial<AxisSettings>) => change({ [key]: { ...axis, ...next } })
        const isLeft = key === 'leftYAxisSettings'
        return (
          <Folded key={key} title={title}>
            <Row label="Label">
              <Input aria-label={`Label of the ${title}`} placeholder="None" value={axis.label ?? ''} onValueChange={(label) => set({ label: label || undefined })} />
            </Row>
            {isPoints && <Switch label="Begin at zero" checked={axis.startAtZero === true} onChange={(on) => set({ startAtZero: on || undefined })} />}
            {hasAxes && <Switch label="Begin at zero" checked={(axis.startAtZero ?? look.yAxisAtZero) !== false} onChange={(startAtZero) => set({ startAtZero })} />}
            <Switch label="Show tick labels" checked={axis.showTicks !== false} onChange={(on) => set({ showTicks: on ? undefined : false })} />
            {/* As in PostHog, lines across the chart come from the right axis only if there is no other. */}
            <Switch label="Show grid lines" checked={axis.showGridLines !== false} onChange={(on) => set({ showGridLines: on ? undefined : false })} />
            {isLeft && !isPoints && <Switch label="Show border" checked={look.showYAxisBorder !== false} onChange={(on) => change({ showYAxisBorder: on ? undefined : false })} />}
            <Choices label={`Scale of the ${title}`} name="Scale" options={SCALES} value={axis.scale ?? 'linear'} onChange={(scale) => set({ scale: scale === 'linear' ? undefined : scale })} />
          </Folded>
        )
      })}
      {(isLine || isPoints) && (
        <Folded title="Lines">
          {isLine ? (
            <>
              <Choices label="Line style" options={[{ value: 'smooth', label: 'Smooth' }, { value: 'linear', label: 'Straight' }]} value={isSmooth(look) ? 'smooth' : 'linear'} onChange={(curve) => change({ chartStyle: { ...look.chartStyle, curve } })} />
              <Switch
                label="Show last point as incomplete"
                hint="Dashes the line into the last point. Turn this on when the last row covers a period that hasn't ended, such as today."
                checked={look.showLastPointAsIncomplete === true}
                onChange={(on) => change({ showLastPointAsIncomplete: on || undefined })}
              />
              <Switch label="Show moving average" checked={look.showMovingAverage === true} onChange={(on) => change({ showMovingAverage: on || undefined })} />
              {look.showMovingAverage === true && (
                <Row label="Intervals">
                  <NumberBox label="Intervals of the moving average" min={2} max={100} value={look.movingAverageIntervals ?? 3} onChange={(movingAverageIntervals) => change({ movingAverageIntervals })} />
                </Row>
              )}
            </>
          ) : (
            <Switch label="Show trend lines" checked={scatter.showBestFit === true} onChange={(on) => change({ scatter: { ...scatter, showBestFit: on || undefined } })} />
          )}
        </Folded>
      )}
      {(hasAxes || isFlat) && (
        <Folded title="Goal lines" tag={goals.length > 0 ? String(goals.length) : undefined}>
          <GoalLines goals={goals} usual={meanOf(data, y)} onChange={(goalLines) => change({ goalLines: goalLines.length > 0 ? goalLines : undefined })} />
        </Folded>
      )}
    </div>
  )
}

const ROTATIONS = [0, -45, -90, 45, 90].map((value) => ({ value, label: `${value}°` }))
const SIZES = [8, 10, 12, 14, 16, 20, 24, 32].map((value) => ({ value, label: `${value}px` }))
const GAPS = [{ value: 0, label: 'None' }, { value: 0.1, label: 'Small' }, { value: 0.2, label: 'Medium' }, { value: 0.4, label: 'Large' }]
const LEVELS = [
  { value: 'all', label: 'All' },
  { value: 'none', label: 'None' },
  { value: 'dashboard_item', label: 'Insight' },
  { value: 'dashboard', label: 'Dashboard' },
  { value: 'project', label: 'Project' },
  { value: 'organization', label: 'Organization' },
]

interface ChoicesProps<T extends string> {
  label: string
  /** What is written above it, if that is shorter. */
  name?: string
  options: readonly { value: T; label: string }[]
  value: T
  onChange: (value: T) => void
}

function Choices<T extends string>({ label, name = label, options, value, onChange }: ChoicesProps<T>) {
  return (
    <Row label={name}>
      <Select aria-label={label} options={options} value={value} onChange={onChange} />
    </Row>
  )
}

/** One of a few numbers, or the stored one if that is another. */
function NumberChoices({ label, options, value, onChange }: { label: string; options: readonly { value: number; label: string }[]; value: number; onChange: (value: number) => void }) {
  const all = options.some((one) => one.value === value) ? options : [...options, { value, label: String(value) }]
  return <Choices label={label} options={all.map((one) => ({ value: String(one.value), label: one.label }))} value={String(value)} onChange={(next) => onChange(Number(next))} />
}

const SCALES = [
  { value: 'linear', label: 'Linear' },
  { value: 'logarithmic', label: 'Logarithmic' },
] as const

function MetricTab({ settings, onChange }: { settings: MetricSettings; onChange: (settings: MetricSettings) => void }) {
  const change = (next: MetricSettings) => onChange({ ...settings, ...next })
  const color = (label: string, key: 'changeIncreaseColor' | 'changeDecreaseColor' | 'lineIncreaseColor' | 'lineDecreaseColor', usual: string) => (
    <div className="flex items-center justify-between gap-2">
      <span aria-hidden>{label}</span>
      <ColorInput label={label} value={settings[key] ?? usual} onChange={(value) => change({ [key]: value })} />
    </div>
  )
  return (
    <div className="flex flex-col gap-3">
      <Row label="Summary">
        <Select
          aria-label="Summary"
          options={[{ value: 'total', label: 'Total' }, { value: 'average', label: 'Average' }, { value: 'latest', label: 'Latest' }]}
          value={settings.summary ?? 'latest'}
          onChange={(summary) => change({ summary })}
        />
      </Row>
      <Switch label="Show change" checked={settings.showChange !== false} onChange={(on) => change({ showChange: on ? undefined : false })} />
      {settings.showChange !== false && (
        <>
          {color('Increase color', 'changeIncreaseColor', INCREASE)}
          {color('Decrease color', 'changeDecreaseColor', DECREASE)}
        </>
      )}
      <Switch label="Color line by direction" checked={settings.colorByDirection === true} onChange={(on) => change({ colorByDirection: on || undefined })} />
      {settings.colorByDirection === true && (
        <>
          {color('Line color when up', 'lineIncreaseColor', INCREASE)}
          {color('Line color when down', 'lineDecreaseColor', DECREASE)}
        </>
      )}
    </div>
  )
}

const isOverTime = ({ columns, types }: Rows, { x }: Choice) => x !== null && isTime(types[columns.indexOf(x)])

/** The mean of the numbers that are drawn, where a new line begins. */
function meanOf({ columns, rows }: Rows, names: readonly string[]): number {
  const places = names.map((name) => columns.indexOf(name))
  const values = rows.flatMap((row) => places.map((at) => toNumber(row[at]))).filter((value) => value !== null)
  return values.length === 0 ? 0 : Math.round(values.reduce((sum, value) => sum + value, 0) / values.length)
}

/** Lines at a value. Those that PostHog calculates from the numbers keep how they are calculated. */
function GoalLines({ goals, usual, onChange }: { goals: StoredGoal[]; /** Of a new one. */ usual: number; onChange: (goals: StoredGoal[]) => void }) {
  return (
    <>
      {goals.map((goal, index) => {
        const { label, value, calculation = 'fixed', borderColor, displayLabel = true, position = 'end' } = goal
        const number = index + 1
        const change = (next: Partial<StoredGoal>) => onChange(goals.with(index, { ...goal, ...next }))
        return (
          <div key={index} role="group" aria-label={`Goal line ${number}`} className="flex flex-col gap-1">
            <div className="flex items-center gap-1">
              <ColorMenu label={`Color of goal line ${number}`} value={borderColor} automatic="var(--color-muted)" colors={SERIES_COLORS} onChange={(color) => change({ borderColor: color })} />
              <span className="ml-auto flex">
                <Popover align="end" label="Label settings" trigger={<IconButton size="sm" label={`Settings of goal line ${number}`} icon={<Settings size={14} aria-hidden />} />}>
                  <div className="flex w-56 flex-col gap-3 p-3">
                    <Switch label="Show label" checked={displayLabel} onChange={(on) => change({ displayLabel: on })} />
                    <Row label="Label position">
                      <Select aria-label="Label position" disabled={!displayLabel} options={[{ value: 'start', label: 'Start' }, { value: 'end', label: 'End' }]} value={position} onChange={(next) => change({ position: next })} />
                    </Row>
                  </div>
                </Popover>
                <IconButton size="sm" label={`Delete goal line ${number}`} icon={<Trash2 size={14} aria-hidden />} onClick={() => onChange(goals.toSpliced(index, 1))} />
              </span>
            </div>
            <div className="flex items-center gap-1">
              <div className="min-w-0 flex-1">
                <Input aria-label={`Label of goal line ${number}`} placeholder="Label" value={label} onValueChange={(next) => change({ label: next })} />
              </div>
              {calculation === 'fixed' ? (
                <NumberBox label={`Value of goal line ${number}`} whole={false} value={value} onChange={(next) => next !== undefined && change({ value: next })} />
              ) : (
                <span className="text-xs text-muted">{calculation} of the values</span>
              )}
            </div>
          </div>
        )
      })}
      <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => onChange([...goals, { label: 'Q4 Goal', value: usual }])}>
        Add goal line
      </Button>
    </>
  )
}

/** Names and numbers of the columns of a table. */
function TableColumns({ data, look, onChange }: { data: Rows; look: TableLook; onChange: (look: TableLook) => void }) {
  const names = [...new Set(data.columns)]
  const typeOf = (name: string) => data.types[data.columns.indexOf(name)] ?? ''
  const setColumn = (name: string, settings: ColumnSettings) => {
    const others = records<{ column: string; settings?: ColumnSettings }>(look.columns).filter((one) => one.column !== name)
    const kept = tidy(settings)
    onChange({ ...look, columns: kept ? [...others, { column: name, settings: kept }] : others })
  }
  return names.map((name) => {
    const settings = record<ColumnSettings>(settingsOf(look, name))
    const label = settings.display?.label
    return (
      <Folded key={name} title={name} tag={typeName(typeOf(name))}>
        <Row label="Label">
          <Input aria-label={`Label of ${name}`} placeholder={name} value={typeof label === 'string' ? label : ''} onValueChange={(text) => setColumn(name, { ...settings, display: { ...settings.display, label: text || undefined } })} />
        </Row>
        {isNumeric(typeOf(name)) && <Format name={name} value={record<Formatting>(settings.formatting)} onChange={(formatting) => setColumn(name, { ...settings, formatting })} />}
      </Folded>
    )
  })
}

/** Colours of cells by their values. */
function RulesTab({ data, chart, looks: { table: look }, onChange: onChart }: SettingsBarProps) {
  const names = [...new Set(data.columns)]
  const typeOf = (name: string) => data.types[data.columns.indexOf(name)] ?? ''
  const rules = records<Rule>(look.conditionalFormatting)
  const setRules = (next: Rule[]) => onChart({ ...chart, table: { ...look, conditionalFormatting: next } })
  const add = () => {
    const columnName = names.find((name) => isNumeric(typeOf(name))) ?? names[0] ?? ''
    const templateId = isNumeric(typeOf(columnName)) ? 'greater_than' : 'equals'
    const id = crypto.randomUUID?.() ?? `${Date.now()}`
    setRules([...rules, { id, templateId, columnName, input: '', color: CELL_COLORS.Green, colorMode: 'light', bytecode: bytecodeOf(templateId) }])
  }
  return (
    <div className="flex flex-col gap-3">
      <p className="text-xs text-muted">The first rule that fits a value gives its cell the colour.</p>
      {rules.map((rule, index) => {
        const change = (next: Partial<Rule>) => setRules(rules.with(index, { ...rule, ...next }))
        const type = typeOf(rule.columnName)
        const hasOrder = isNumeric(type) || isTime(type)
        const number = index + 1
        const condition = CONDITIONS.find(({ value }) => value === rule.templateId)
        const setCondition = (templateId: Condition) => ({ templateId, bytecode: bytecodeOf(templateId), ...(CONDITIONS.find(({ value }) => value === templateId)?.noInput && { input: '' }) })
        return (
          <div key={rule.id} role="group" aria-label={`Rule ${number}`} className="flex flex-col gap-2 rounded-md border border-line p-2.5">
            <div className="flex items-center gap-2">
              {dot(rule.color)}
              <span className="min-w-0 flex-1 truncate font-medium">
                {rule.columnName} {condition?.sign} {condition?.noInput ? '' : rule.input}
              </span>
              <IconButton size="sm" label={`Delete rule ${number}`} icon={<X size={14} aria-hidden />} onClick={() => setRules(rules.toSpliced(index, 1))} />
            </div>
            <Select
              aria-label={`Column of rule ${number}`}
              options={names.map((name) => ({ value: name, label: name, description: typeName(typeOf(name)) }))}
              value={rule.columnName}
              onChange={(columnName) => {
                const fits = isNumeric(typeOf(columnName)) || isTime(typeOf(columnName)) || !condition?.numbersOnly
                change({ columnName, ...(!fits && setCondition('equals')) })
              }}
            />
            <Select
              aria-label={`Condition of rule ${number}`}
              options={CONDITIONS.filter(({ numbersOnly }) => hasOrder || !numbersOnly).map(({ value, label }) => ({ value, label }))}
              value={rule.templateId}
              onChange={(templateId) => change(setCondition(templateId))}
            />
            <div className="flex items-center gap-1">
              <ColorMenu
                label={`Colour of rule ${number}`}
                value={rule.color}
                colors={Object.entries(CELL_COLORS)}
                onChange={(color) => color !== undefined && change({ color, colorMode: 'light' })}
              />
              {!condition?.noInput && <Input aria-label={`Value of rule ${number}`} placeholder="value" value={rule.input ?? ''} onValueChange={(input) => change({ input })} />}
            </div>
          </div>
        )
      })}
      <div>
        <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={add}>
          Add rule
        </Button>
      </div>
    </div>
  )
}
