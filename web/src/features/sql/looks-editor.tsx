import { Plus, X } from 'lucide-react'
import type { ReactNode } from 'react'

import { Button, IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { Drawing, Goals, NumberBox, Setting } from '@/features/insights/parts'

import { type Choice, isNumeric, isTime, type Rows, toLabel } from './chart-data'
import {
  type AxisSettings,
  bytecodeOf,
  type ChartLook,
  colorLook,
  type ColumnSettings,
  type Condition,
  CONDITIONS,
  type Formatting,
  PALETTE,
  record,
  records,
  type Rule,
  settingsOf,
  type StoredGoal,
  type TableLook,
  tidy,
  type ValueLook,
  valueKey,
} from './looks'
import type { Display, StoredLooks } from './node'

const COLORS = ['Blue', 'Orange', 'Teal', 'Yellow', 'Pink', 'Green', 'Purple', 'Red']
/** Soft ones, behind text. */
const CELL_COLORS = { Red: '#ffadad', Orange: '#ffd6a5', Yellow: '#fdffb6', Green: '#c1fba4', Blue: '#a0c4ff', Purple: '#bdb2ff' }

const KINDS = [
  { value: 'auto', label: 'As the chart' },
  { value: 'line', label: 'Line' },
  { value: 'area', label: 'Area' },
  { value: 'bar', label: 'Bars' },
] as const
const SIDES = [
  { value: 'left', label: 'Left axis' },
  { value: 'right', label: 'Right axis' },
] as const
const STYLES = [
  { value: 'none', label: 'As it is' },
  { value: 'number', label: '12,345.6' },
  { value: 'short', label: '12.3K' },
  { value: 'percent', label: '0.5 as 50%' },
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
      <Select inline aria-label={`Format of ${name}`} options={STYLES} value={value.style ?? 'none'} onChange={(style) => change({ style: style === 'none' ? undefined : style })} />
      <div className="w-20">
        <Input aria-label={`Text before ${name}`} placeholder="Before" value={value.prefix ?? ''} onValueChange={(prefix) => change({ prefix: prefix || undefined })} />
      </div>
      <div className="w-20">
        <Input aria-label={`Text after ${name}`} placeholder="After" value={value.suffix ?? ''} onValueChange={(suffix) => change({ suffix: suffix || undefined })} />
      </div>
      <NumberBox label={`Decimals of ${name}`} optional min={0} max={10} placeholder="Decimals" value={value.decimalPlaces} onChange={(decimalPlaces) => change({ decimalPlaces })} />
    </>
  )
}

function Part({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div role="group" aria-label={title} className="flex flex-col gap-2">
      <span className="font-medium">{title}</span>
      {children}
    </div>
  )
}

/** The settings are many and seldom needed. */
function Folded({ title, children }: { title: string; children: ReactNode }) {
  return (
    <details className="mb-4 rounded-md border border-line">
      <summary className="cursor-pointer px-3 py-2 font-medium">{title}</summary>
      <div className="flex flex-col gap-5 border-t border-line p-3">{children}</div>
    </details>
  )
}

interface ChartLooksProps {
  data: Rows
  choice: Choice
  display: Exclude<Display, 'ActionsTable' | 'Auto'>
  looks: StoredLooks
  onChange: (looks: Partial<StoredLooks>) => void
}

/** More values than this are found with a filter, and not in a list. */
const MOST = 25

/** Colours, names, numbers and axes of a chart. */
export function ChartLooks({ data, choice, display, looks, onChange }: ChartLooksProps) {
  const { look, columns } = looks
  const isNumber = display === 'BoldNumber'
  const isPie = display === 'ActionsPie' || display === 'ActionsDonut'
  const isFlat = display === 'ActionsBarValue'
  const hasAxes = !isNumber && !isPie && !isFlat
  const y = isNumber ? choice.y.slice(0, 1) : choice.y
  const change = (next: Partial<ChartLook>) => onChange({ look: tidy({ ...look, ...next }) ?? {} })
  const changeColumn = (name: string, settings: ColumnSettings) => onChange({ columns: { ...columns, [name]: tidy(settings) } })
  const values = choice.breakdown === null ? [] : [...new Map(data.rows.map((row) => row[data.columns.indexOf(choice.breakdown!)]).map((value) => [valueKey(value), toLabel(value)]))]
  const byValue = record<Record<string, ValueLook>>(look.resultCustomizations)
  const changeValue = (key: string, next: Partial<ValueLook>) => {
    const { assignmentBy: _by, ...one } = { ...byValue[key], ...next }
    const kept = tidy(one)
    change({ resultCustomizations: { ...byValue, [key]: kept && { assignmentBy: 'value', ...kept } } })
  }
  const isRight = (name: string) => columns[name]?.display?.yAxisPosition === 'right'
  const sides = [
    ...(y.every(isRight) ? [] : [{ key: 'leftYAxisSettings' as const, title: 'Left axis' }]),
    ...(y.some(isRight) ? [{ key: 'rightYAxisSettings' as const, title: 'Right axis' }] : []),
  ]
  return (
    <Folded title="Colours, names and axes">
      <Part title={isNumber ? 'Number' : 'Columns'}>
        {y.map((name, index) => {
          const settings = record<ColumnSettings>(columns[name])
          const display = record<NonNullable<ColumnSettings['display']>>(settings.display)
          const changeDisplay = (next: Partial<typeof display>) => changeColumn(name, { ...settings, display: { ...display, ...next } })
          return (
            <div key={name} className="flex flex-wrap items-center gap-2">
              <span className="min-w-28 truncate text-muted">{name}</span>
              {!isNumber && (
                <>
                  {choice.breakdown === null && !(isPie && y.length === 1) && (
                    <ColorMenu
                      label={`Colour of ${name}`}
                      value={typeof display.color === 'string' ? display.color : undefined}
                      automatic={`var(--chart-${(index % COLORS.length) + 1})`}
                      colors={SERIES_COLORS}
                      onChange={(color) => changeDisplay({ color })}
                    />
                  )}
                  <div className="w-36">
                    <Input aria-label={`Name of ${name}`} placeholder={name} value={display.label ?? ''} onValueChange={(label) => changeDisplay({ label: label || undefined })} />
                  </div>
                </>
              )}
              <Format name={name} value={record<Formatting>(settings.formatting)} onChange={(formatting) => changeColumn(name, { ...settings, formatting })} />
              {hasAxes && (
                <>
                  <Select inline aria-label={`Drawing of ${name}`} options={KINDS} value={display.displayType ?? 'auto'} onChange={(kind) => changeDisplay({ displayType: kind === 'auto' ? undefined : kind })} />
                  <Select inline aria-label={`Axis of ${name}`} options={SIDES} value={display.yAxisPosition ?? 'left'} onChange={(side) => changeDisplay({ yAxisPosition: side === 'left' ? undefined : side })} />
                  {choice.breakdown === null && (
                    <Switch label="Trend line" checked={display.trendLine === true} onChange={(on) => changeDisplay({ trendLine: on || undefined })} />
                  )}
                </>
              )}
            </div>
          )
        })}
      </Part>
      {values.length > 0 && hasAxes && (
        <Part title={`Values of ${choice.breakdown}`}>
          {values.slice(0, MOST).map(([key, label], index) => (
            <div key={key} className="flex flex-wrap items-center gap-2">
              <span className="min-w-28 truncate text-muted">{label}</span>
              <ColorMenu
                label={`Colour of ${label}`}
                value={byValue[key]?.customColor ?? byValue[key]?.color}
                automatic={`var(--chart-${(index % COLORS.length) + 1})`}
                colors={SERIES_COLORS}
                onChange={(customColor) => changeValue(key, { customColor, color: undefined })}
              />
              <div className="w-36">
                <Input aria-label={`Name of ${label}`} placeholder={label} value={byValue[key]?.label ?? ''} onValueChange={(text) => changeValue(key, { label: text || undefined })} />
              </div>
            </div>
          ))}
          {values.length > MOST && <p className="text-muted">Only the first {MOST} values can be changed here.</p>}
        </Part>
      )}
      {hasAxes &&
        sides.map(({ key, title }) => {
          const axis = record<AxisSettings>(look[key])
          const changeAxis = (next: Partial<AxisSettings>) => change({ [key]: { ...axis, ...next } })
          const side = title.toLowerCase()
          return (
            <Part key={key} title={title}>
              <div className="flex flex-wrap items-center gap-4">
                <div className="w-44">
                  <Input aria-label={`Name of the ${side}`} placeholder="Name beside it" value={axis.label ?? ''} onValueChange={(label) => changeAxis({ label: label || undefined })} />
                </div>
                <Switch label="Logarithmic" checked={axis.scale === 'logarithmic'} onChange={(on) => changeAxis({ scale: on ? 'logarithmic' : undefined })} />
                <Switch label="Start at zero" checked={(axis.startAtZero ?? look.yAxisAtZero) !== false} onChange={(startAtZero) => changeAxis({ startAtZero })} />
                {key === 'leftYAxisSettings' && (
                  <Switch label="Lines across" checked={axis.showGridLines !== false} onChange={(on) => changeAxis({ showGridLines: on ? undefined : false })} />
                )}
                <Switch label="Numbers" checked={axis.showTicks !== false} onChange={(on) => changeAxis({ showTicks: on ? undefined : false })} />
              </div>
            </Part>
          )
        })}
      {!isNumber && (
        <Part title="Chart">
          <div className="flex flex-wrap items-center gap-4">
            <Switch label="Legend" checked={look.showLegend !== false} onChange={(on) => change({ showLegend: on ? undefined : false })} />
            {hasAxes && (
              <>
                <Switch label="Values on the chart" checked={look.showValuesOnSeries === true} onChange={(on) => change({ showValuesOnSeries: on || undefined })} />
                <Switch label="Missing values as 0" checked={look.showNullsAsZero === true} onChange={(on) => change({ showNullsAsZero: on || undefined })} />
                {display === 'ActionsStackedBar' && (
                  <Switch label="Shares of 100%" checked={look.stackBars100 === true} onChange={(on) => change({ stackBars100: on || undefined })} />
                )}
                <Switch label="Moving average" checked={look.showMovingAverage === true} onChange={(on) => change({ showMovingAverage: on || undefined })} />
                {look.showMovingAverage === true && (
                  <NumberBox label="Periods of the moving average" min={2} max={100} value={look.movingAverageIntervals ?? 3} onChange={(movingAverageIntervals) => change({ movingAverageIntervals })} />
                )}
              </>
            )}
            {(isFlat || display === 'ActionsBar') && y.length === 1 && choice.breakdown === null && !isOverTime(data, choice) && (
              <Switch label="A colour for each bar" checked={look.colorBarsByCategory === true} onChange={(on) => change({ colorBarsByCategory: on || undefined })} />
            )}
          </div>
          {look.showLegend !== false && (
            <Drawing filter={{ ...look, showLegend: true }} hasLines={display === 'ActionsLineGraph' || display === 'ActionsAreaGraph'} onChange={change} />
          )}
          {hasAxes && (
            <>
              <Setting label="Name below">
                <div className="w-44">
                  <Input aria-label="Name of the X axis" value={look.xAxisLabel ?? ''} onValueChange={(xAxisLabel) => change({ xAxisLabel: xAxisLabel || undefined })} />
                </div>
              </Setting>
              <GoalLines goals={records<StoredGoal>(look.goalLines)} onChange={(goalLines) => change({ goalLines: goalLines.length > 0 ? goalLines : undefined })} />
            </>
          )}
        </Part>
      )}
    </Folded>
  )
}

const isOverTime = ({ columns, types }: Rows, { x }: Choice) => x !== null && isTime(types[columns.indexOf(x)])

/** Lines at a value. Those that PostHog calculates from the numbers can only be removed here. */
function GoalLines({ goals, onChange }: { goals: StoredGoal[]; onChange: (goals: StoredGoal[]) => void }) {
  const isFixed = ({ calculation = 'fixed' }: StoredGoal) => calculation === 'fixed'
  const others = goals.filter((goal) => !isFixed(goal))
  return (
    <>
      {others.map((goal, index) => (
        <div key={index} className="flex items-center gap-2">
          <span>
            {goal.label} <span className="text-muted">({goal.calculation} of the values)</span>
          </span>
          <IconButton label={`Remove ${goal.label}`} icon={<X size={14} aria-hidden />} onClick={() => onChange(goals.filter((other) => other !== goal))} />
        </div>
      ))}
      <Goals goals={goals.filter(isFixed)} onChange={(fixed) => onChange([...others, ...fixed])} />
    </>
  )
}

/** Names, numbers and colours by value of a table. */
export function TableLooks({ data, look, onChange }: { data: Rows; look: TableLook; onChange: (look: TableLook) => void }) {
  const names = [...new Set(data.columns)]
  const typeOf = (name: string) => data.types[data.columns.indexOf(name)] ?? ''
  const rules = records<Rule>(look.conditionalFormatting)
  const setRules = (next: Rule[]) => onChange({ ...look, conditionalFormatting: next })
  const setColumn = (name: string, settings: ColumnSettings) => {
    const others = records<{ column: string; settings?: ColumnSettings }>(look.columns).filter((one) => one.column !== name)
    const kept = tidy(settings)
    onChange({ ...look, columns: kept ? [...others, { column: name, settings: kept }] : others })
  }
  const add = () => {
    const columnName = names.find((name) => isNumeric(typeOf(name))) ?? names[0] ?? ''
    const templateId = isNumeric(typeOf(columnName)) ? 'greater_than' : 'equals'
    const id = crypto.randomUUID?.() ?? `${Date.now()}`
    setRules([...rules, { id, templateId, columnName, input: '', color: CELL_COLORS.Green, colorMode: 'light', bytecode: bytecodeOf(templateId) }])
  }
  return (
    <Folded title="Names, numbers and colours of cells">
      <Part title="Columns">
        {names.map((name) => {
          const settings = record<ColumnSettings>(settingsOf(look, name))
          const label = settings.display?.label
          return (
            <div key={name} className="flex flex-wrap items-center gap-2">
              <span className="min-w-28 truncate text-muted">{name}</span>
              <div className="w-36">
                <Input aria-label={`Name of ${name}`} placeholder={name} value={typeof label === 'string' ? label : ''} onValueChange={(text) => setColumn(name, { ...settings, display: { ...settings.display, label: text || undefined } })} />
              </div>
              {isNumeric(typeOf(name)) && <Format name={name} value={record<Formatting>(settings.formatting)} onChange={(formatting) => setColumn(name, { ...settings, formatting })} />}
            </div>
          )
        })}
      </Part>
      <Part title="Colours of cells">
        <p className="text-muted">The first rule that fits a value gives its cell the colour.</p>
        {rules.map((rule, index) => {
          const change = (next: Partial<Rule>) => setRules(rules.with(index, { ...rule, ...next }))
          const type = typeOf(rule.columnName)
          const hasOrder = isNumeric(type) || isTime(type)
          const number = index + 1
          const { noInput = false } = CONDITIONS.find(({ value }) => value === rule.templateId) ?? {}
          const setCondition = (templateId: Condition) => ({ templateId, bytecode: bytecodeOf(templateId), ...(CONDITIONS.find(({ value }) => value === templateId)?.noInput && { input: '' }) })
          return (
            <div key={rule.id} className="flex flex-wrap items-center gap-2">
              <ColorMenu
                label={`Colour of rule ${number}`}
                value={rule.color}
                colors={Object.entries(CELL_COLORS)}
                onChange={(color) => color !== undefined && change({ color, colorMode: 'light' })}
              />
              <Select
                inline
                aria-label={`Column of rule ${number}`}
                options={names.map((name) => ({ value: name, label: name }))}
                value={rule.columnName}
                onChange={(columnName) => {
                  const fits = isNumeric(typeOf(columnName)) || isTime(typeOf(columnName)) || !CONDITIONS.find(({ value }) => value === rule.templateId)?.numbersOnly
                  change({ columnName, ...(!fits && setCondition('equals')) })
                }}
              />
              <Select
                inline
                aria-label={`Condition of rule ${number}`}
                options={CONDITIONS.filter(({ numbersOnly }) => hasOrder || !numbersOnly).map(({ value, label }) => ({ value, label }))}
                value={rule.templateId}
                onChange={(templateId) => change(setCondition(templateId))}
              />
              {!noInput && (
                <div className="w-36">
                  <Input aria-label={`Value of rule ${number}`} placeholder="Value" value={rule.input ?? ''} onValueChange={(input) => change({ input })} />
                </div>
              )}
              <IconButton label={`Remove rule ${number}`} icon={<X size={14} aria-hidden />} onClick={() => setRules(rules.toSpliced(index, 1))} />
            </div>
          )
        })}
        <div>
          <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={add}>
            Add rule
          </Button>
        </div>
      </Part>
    </Folded>
  )
}
