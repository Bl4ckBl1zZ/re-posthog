import type { GoalLine, PieChartProps, TimeSeriesChartProps } from '@/charts'

/** The settings of an SQL chart, in PostHog's words, that say how its axes, values and bars look. */
interface StoredLook {
  xAxisDateFormat?: unknown
  xAxisTickRotation?: unknown
  showXAxisTicks?: unknown
  showXAxisBorder?: unknown
  showYAxisBorder?: unknown
  valueLabelPosition?: unknown
  valueLabelBackground?: unknown
  valueLabelColor?: unknown
  valueLabelBackgroundColor?: unknown
  valueLabelFontSize?: unknown
  valueLabelRotation?: unknown
  barGap?: unknown
  showTotalRow?: unknown
  showLastPointAsIncomplete?: unknown
  showPieTotal?: unknown
  pie?: unknown
}

const text = (value: unknown) => (typeof value === 'string' && value !== '' ? value : undefined)
const number = (value: unknown) => (typeof value === 'number' && Number.isFinite(value) ? value : undefined)
const flag = (value: unknown) => (typeof value === 'boolean' ? value : undefined)

type Extras = Pick<TimeSeriesChartProps, 'bottomAxis' | 'leftBorder' | 'barGap' | 'valueLook' | 'showTotal' | 'openEnd'>

/** For `TimeSeriesChart` and `CategoryChart`. */
export function axisExtras(stored: object): Extras {
  const look = stored as StoredLook
  return {
    bottomAxis: {
      labels: flag(look.showXAxisTicks),
      border: flag(look.showXAxisBorder),
      rotation: number(look.xAxisTickRotation),
      dates: text(look.xAxisDateFormat),
    },
    leftBorder: look.showYAxisBorder !== false,
    barGap: number(look.barGap),
    valueLook: {
      position: look.valueLabelPosition === 'center' ? 'center' : undefined,
      background: flag(look.valueLabelBackground),
      color: text(look.valueLabelColor),
      backgroundColor: text(look.valueLabelBackgroundColor),
      size: number(look.valueLabelFontSize),
      rotation: number(look.valueLabelRotation),
    },
    showTotal: flag(look.showTotalRow),
    openEnd: look.showLastPointAsIncomplete === true,
  }
}

/** For `PieChart`: its total, and whether its parts say their value. */
export function pieExtras(stored: object): Pick<PieChartProps, 'total' | 'showValues' | 'names' | 'labels'> {
  const look = stored as StoredLook
  const pie = (typeof look.pie === 'object' && look.pie !== null ? look.pie : {}) as { showTotal?: unknown; valueDisplay?: unknown; sliceContent?: unknown }
  const total = flag(pie.showTotal) ?? flag(look.showPieTotal)
  return {
    ...(total !== undefined && { total }),
    showValues: pie.valueDisplay === 'absolute',
    names: pie.sliceContent !== 'values',
    labels: pie.sliceContent !== 'none',
  }
}

/** Whether a column counts in the total at the pointer, from the `display` of its settings. */
export const isLeftOut = (display: object): boolean => (display as { excludeFromTotal?: unknown }).excludeFromTotal === true

/** The looks of one stored goal line. */
export function goalExtras(stored: object): Pick<GoalLine, 'color' | 'hidesLabel' | 'labelAt'> {
  const goal = stored as { borderColor?: unknown; displayLabel?: unknown; position?: unknown }
  return { color: text(goal.borderColor), hidesLabel: goal.displayLabel === false, labelAt: goal.position === 'start' ? 'start' : undefined }
}
