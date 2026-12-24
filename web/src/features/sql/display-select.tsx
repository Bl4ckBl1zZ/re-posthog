import { Select as Base } from '@base-ui/react/select'
import { ChartArea, ChartBar, ChartColumn, ChartColumnStacked, ChartLine, ChartNoAxesColumn, ChartPie, ChartScatter, Check, ChevronsUpDown, Circle, Grid3x3, Hash, type LucideIcon, RectangleHorizontal, Sparkles, Table2, TrendingUp } from 'lucide-react'

import { CONTROL } from '@/components/field'
import { POPUP, POPUP_GROUP_LABEL, POPUP_ITEM } from '@/components/popup'
import { cx } from '@/lib/cx'

import { isNumeric, type Rows } from './chart-data'
import { type Display, DISPLAYS } from './node'
import { drawnAs } from './sql-chart'

const ICONS: Record<Display, LucideIcon> = {
  Auto: Sparkles,
  ActionsTable: Table2,
  BoldNumber: Hash,
  ActionsLineGraph: ChartLine,
  Metric: TrendingUp,
  ActionsBar: ChartColumn,
  ActionsBarValue: ChartBar,
  ActionsStackedBar: ChartColumnStacked,
  ActionsAreaGraph: ChartArea,
  ActionsPie: ChartPie,
  ActionsDonut: Circle,
  ActionsProportionBar: RectangleHorizontal,
  ScatterPlot: ChartScatter,
  BoxPlot: ChartNoAxesColumn,
  TwoDimensionalHeatmap: Grid3x3,
}
const GROUPS = ['Auto', 'Table', 'Charts'] as const
const LABELS = Object.fromEntries(DISPLAYS.map(({ value, label }) => [value, label])) as Record<Display, string>

/** Why these columns cannot be drawn in this way. */
export function reasonAgainst(display: Display, { columns, types }: Rows): string | undefined {
  const numbers = types.filter(isNumeric).length
  switch (display) {
    case 'Auto':
    case 'ActionsTable':
    case 'TwoDimensionalHeatmap':
      return undefined
    case 'ActionsLineGraph':
    case 'ActionsAreaGraph':
      return columns.length > 1 && numbers > 0 ? undefined : 'Requires at least two columns, including one numeric column'
    case 'ActionsBarValue':
      return numbers > 0 && numbers < columns.length ? undefined : 'Requires a category column and a numeric column'
    case 'ScatterPlot':
      return numbers > 1 ? undefined : 'Requires at least two numeric columns, one for each axis'
    case 'BoxPlot':
      return numbers >= 6 ? undefined : 'Requires six numeric summary columns'
    default:
      return numbers > 0 ? undefined : 'Requires at least one numeric column'
  }
}

/** How the rows are drawn. */
export function DisplaySelect({ value, data, onChange }: { value: Display; data: Rows | undefined; onChange: (display: Display) => void }) {
  const labelOf = (display: Display) => (display === 'Auto' && data ? `Auto (${LABELS[drawnAs('Auto', data)]})` : LABELS[display])
  const Icon = ICONS[value]
  return (
    <Base.Root<Display> value={value} onValueChange={(next) => next !== null && onChange(next)}>
      <Base.Trigger aria-label="Show as" className={cx(CONTROL, 'flex h-7 w-auto shrink-0 items-center gap-2 text-left text-xs')}>
        <Icon size={14} aria-hidden />
        <span>{labelOf(value)}</span>
        <ChevronsUpDown size={12} className="text-muted" aria-hidden />
      </Base.Trigger>
      <Base.Portal>
        <Base.Positioner alignItemWithTrigger={false} align="end" sideOffset={4} className="z-50">
          <Base.Popup className={cx(POPUP, 'max-h-[min(32rem,var(--available-height))] max-w-72 overflow-y-auto p-1')}>
            <Base.List>
              {GROUPS.map((group) => (
                <Base.Group key={group}>
                  <Base.GroupLabel className={POPUP_GROUP_LABEL}>{group}</Base.GroupLabel>
                  {DISPLAYS.filter((one) => one.group === group).map(({ value: display }) => {
                    const reason = data && reasonAgainst(display, data)
                    const Own = ICONS[display]
                    return (
                      // What is chosen already stays possible, whatever the rows are now.
                      <Base.Item key={display} value={display} disabled={reason !== undefined && display !== value} className={cx(POPUP_ITEM, 'relative pr-8')}>
                        <Own size={14} aria-hidden className="shrink-0" />
                        <span className="flex flex-col">
                          <Base.ItemText>{labelOf(display)}</Base.ItemText>
                          {reason && <span className="text-xs text-muted">{reason}</span>}
                        </span>
                        <Base.ItemIndicator className="absolute right-2 text-accent">
                          <Check size={14} aria-hidden />
                        </Base.ItemIndicator>
                      </Base.Item>
                    )
                  })}
                </Base.Group>
              ))}
            </Base.List>
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  )
}
