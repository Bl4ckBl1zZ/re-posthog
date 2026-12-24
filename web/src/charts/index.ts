/*
 * Charts without a chart library: canvas for series, SVG and HTML for the rest.
 *
 * Compared on 2026-12-22 with 20 line charts of 50 series and 365 points. Size is
 * minified and gzipped without React; time is until the frame after drawing.
 *   this folder      35 KB (+17 KB map, loaded when used)   ~550 ms
 *   uPlot 1.6.32     24 KB, series only                     ~575 ms   MIT
 *   Chart.js 4.6.3   68 KB, no map, funnel or paths         ~850 ms   MIT
 *   ECharts 6.1.0   237 KB                                  ~675 ms   Apache-2.0
 *   Recharts 3.11.3 147 KB, no map                         ~1000 ms   MIT
 */
export * from './types'
export { BarChart, type BarChartProps } from './BarChart'
export { BoxPlot, type BoxPlotProps } from './BoxPlot'
export { CategoryChart, type CategoryChartProps } from './CategoryChart'
export { FunnelChart, type FunnelChartProps } from './FunnelChart'
export { FunnelTrendChart, type FunnelTrendChartProps, type FunnelTrendPoint } from './FunnelTrendChart'
export { HeatTable, type HeatColumn, type HeatRow, type HeatTableProps } from './HeatTable'
export { LifecycleChart, type LifecycleChartProps } from './LifecycleChart'
export { PathsChart, type PathsChartProps, type PathsNode, type PathsPoint } from './PathsChart'
export { PieChart, type PieChartProps } from './PieChart'
export { RetentionCurves, type RetentionCurvesProps } from './RetentionCurves'
export { RetentionTable, type RetentionPoint, type RetentionProps } from './RetentionTable'
export { SingleNumber, type SingleNumberProps } from './SingleNumber'
export { Sparkline, type SparklineProps } from './Sparkline'
export { StackedBars, type StackedBarsProps } from './StackedBars'
export { StickinessChart, type StickinessChartProps, type StickinessPoint } from './StickinessChart'
export { TimeSeriesChart, type TimeSeriesChartProps } from './TimeSeriesChart'
export { TimeToConvertChart, type TimeToConvertChartProps } from './TimeToConvertChart'
export { PeriodHeatmap, type PeriodHeatmapProps, WeekHeatmap, type WeekHeatmapProps } from './WeekHeatmap'
export { WorldMap, type WorldMapProps } from './WorldMap'
export { PlacesCredit } from './ui/PlacesCredit'
export { ChartCaution } from './core/caution'
export { ChartIcons } from './core/icons'
export { type ChartExports, ChartExportsSlot } from './core/exports'
export { breakdownLabel, formatDuration, formatShare, formatValue } from './core/format'
export { slotColor } from './core/slots'
export { saveCsv, saveJson, saveTable, saveXlsx } from './core/save-rows'
export { download as saveBlob } from './core/png'
export { type TableData } from './core/csv'
export { writeDate } from './core/date-pattern'
export { Swatch } from './ui/Swatch'
export { type Funnel, type FunnelGroup, readFunnel, sortFunnel } from './funnel'
export { type Cohort, readRetention } from './retention'
export { axesBySize, seriesKey, seriesLabels, seriesNames, slots } from './series/trends'
