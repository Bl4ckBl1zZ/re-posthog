import './gallery.css'
import { StrictMode, useState, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import {
  BarChart,
  FunnelChart,
  FunnelTrendChart,
  HeatTable,
  LifecycleChart,
  PathsChart,
  PieChart,
  RetentionCurves,
  RetentionTable,
  SingleNumber,
  Sparkline,
  StickinessChart,
  BREAKDOWN_OTHER,
  TimeSeriesChart,
  BoxPlot,
  PeriodHeatmap,
  TimeToConvertChart,
  WeekHeatmap,
  WorldMap,
  type FunnelStep,
  type TrendResult,
} from '..'
import { boxes, byBrowser, countries, days, funnel, lifecycle, paths, retention, stickiness, trend, week as hoursOfWeek } from './data'

const query = new URLSearchParams(location.search)
const theme = query.get('theme')
if (theme) document.documentElement.dataset.theme = theme

const time = { timezone: 'Europe/Berlin', weekStart: 1, computedAt: '2026-12-22T11:00:00Z' } as const
const month = days(30, '2026-11-23')
const before = days(30, '2026-10-24')

function Card({ name, wide, children }: { name: string; wide?: boolean; children: ReactNode }) {
  return (
    <section
      data-card={name}
      className={`min-w-0 rounded-lg border border-line bg-surface p-4 ${wide ? 'lg:col-span-2' : ''}`}
    >
      <h2 className="mb-2 text-sm font-semibold">{name}</h2>
      {children}
    </section>
  )
}

function Charts() {
  const [picked, setPicked] = useState('nothing')
  const pick = (point: unknown) => setPicked(JSON.stringify(point).slice(0, 200))
  const pair = [
    trend('Pageview', 1, month, 1200),
    trend('Sign up', 2, month, 700, { order: 1 }),
    trend('Purchase', 3, month, 300, { order: 2 }),
  ]
  const browsers = byBrowser(6, month)
  return (
    <>
      <output data-picked className="text-xs text-muted lg:col-span-2">
        Picked: {picked}
      </output>
      <Card name="Line with goal and notes">
        <TimeSeriesChart
          {...time}
          title="Line with goal and notes"
          results={pair}
          interval="day"
          goalLines={[{ label: 'Target', value: 1500 }]}
          annotations={[
            { id: 1, date: '2026-12-02', content: 'Released version 2 with the new checkout' },
            { id: 2, date: '2026-12-14T09:00:00+01:00', content: 'Newsletter' },
            { id: 3, date: '2026-12-14', content: 'Campaign started' },
          ]}
          onPointClick={({ day, value, resultIndex }) => pick({ day, value, resultIndex })}
        />
      </Card>
      <Card name="Compared with previous period">
        <TimeSeriesChart
          {...time}
          title="Compared with previous period"
          interval="day"
          results={[
            { ...trend('Pageview', 1, month, 1200), compare_label: 'current' },
            { ...trend('Pageview', 5, before, 1000), compare_label: 'previous' },
          ]}
        />
      </Card>
      <Card name="Stacked area">
        <TimeSeriesChart {...time} title="Stacked area" results={browsers} interval="day" display="area" stacked />
      </Card>
      <Card name="Share per day">
        <TimeSeriesChart {...time} title="Share per day" results={browsers} interval="day" display="bar" percent />
      </Card>
      <Card name="Stacked bars">
        <TimeSeriesChart {...time} title="Stacked bars" results={browsers} interval="day" display="bar" stacked onPointClick={pick} />
      </Card>
      <Card name="Bars side by side, compared">
        <TimeSeriesChart
          {...time}
          title="Bars side by side, compared"
          interval="week"
          display="bar"
          results={[
            { ...trend('Pageview', 1, days(6, '2026-11-16', 7), 1200), compare_label: 'current' },
            { ...trend('Pageview', 5, days(6, '2026-10-05', 7), 1000), compare_label: 'previous' },
          ]}
        />
      </Card>
      <Card name="Cumulative area">
        <TimeSeriesChart {...time} title="Cumulative area" results={[pair[0]!]} interval="day" display="area" cumulative />
      </Card>
      <Card name="Log scale">
        <TimeSeriesChart
          {...time}
          title="Log scale"
          interval="day"
          log
          results={[trend('Pageview', 1, month, 90000), trend('Sign up', 2, month, 700, { order: 1 }), trend('Purchase', 3, month, 9, { order: 2 })]}
        />
      </Card>
      <Card name="Twenty breakdown values" wide>
        <TimeSeriesChart {...time} title="Twenty breakdown values" results={byBrowser(20, days(180, '2026-06-26'))} interval="day" />
      </Card>
      <Card name="Bars by breakdown">
        <BarChart title="Bars by breakdown" results={byBrowser(8, month)} onPointClick={({ value, resultIndex }) => pick({ value, resultIndex })} />
      </Card>
      <Card name="Vertical bars, compared">
        <BarChart
          title="Vertical bars, compared"
          orientation="vertical"
          results={[
            ...byBrowser(6, month).map((result) => ({ ...result, compare_label: 'current' as const })),
            ...byBrowser(6, before).map((result, i) => ({ ...result, aggregated_value: result.count * (0.7 + i / 10), compare_label: 'previous' as const })),
          ]}
        />
      </Card>
      <Card name="Pie">
        <PieChart title="Pie" results={byBrowser(5, month)} onPointClick={({ value }) => pick({ value })} />
      </Card>
      <Card name="Donut">
        <PieChart title="Donut" donut results={byBrowser(14, month)} />
      </Card>
      <Card name="Number">
        <SingleNumber title="Revenue" value={128430.5} previous={113200} format={{ kind: 'currency', currency: 'EUR' }} trend={pair[0]!.data} onClick={() => pick('number')} />
      </Card>
      <Card name="Number, going the wrong way">
        <SingleNumber title="Load time" value={2.41} previous={1.9} upIsGood={false} format={{ kind: 'duration' }} />
        <p className="mt-2 flex items-center gap-2 text-sm">
          Sparkline <Sparkline title="Pageviews, last 30 days" data={pair[1]!.data} incomplete />
        </p>
      </Card>
      <Card name="World map" wide>
        <WorldMap title="World map" height={420} results={countries} onPointClick={({ value }) => pick({ value })} />
      </Card>
      <Card name="Table with heat colours" wide>
        <HeatTable
          title="Table with heat colours"
          name="Browser"
          scale="column"
          columns={[
            { label: 'Visitors' },
            { label: 'Conversion', format: { kind: 'percentage_scaled' } },
            { label: 'Session', format: { kind: 'duration' } },
            { label: 'Change', format: { kind: 'percentage', postfix: '' } },
          ]}
          rows={byBrowser(8, month).map((result, i) => ({
            label: String(result.breakdown_value),
            values: [result.count, 0.08 - i * 0.007, 340 - i * 31, i === 3 ? null : 18 - i * 6.5],
          }))}
          onCellClick={pick}
        />
      </Card>
      <Card name="Funnel" wide>
        <FunnelChart title="Funnel" results={funnel([12840, 6120, 3980, 2210, 640])} onPointClick={pick} />
      </Card>
      <Card name="Funnel with breakdown">
        <FunnelChart
          title="Funnel with breakdown"
          reference="previous"
          results={[funnel([6400, 3600, 2500], 'Chrome'), funnel([4200, 1700, 1100], 'Safari'), funnel([2240, 820, 380], 'Firefox')]}
        />
      </Card>
      <Card name="Funnel from top to bottom">
        <FunnelChart
          title="Funnel from top to bottom"
          direction="down"
          results={[funnel([6400, 3600, 2500], 'Chrome'), funnel([4200, 1700, 1100], 'Safari')]}
        />
      </Card>
      <Card name="Time to convert">
        <TimeToConvertChart
          title="Time to convert"
          results={{
            bins: [[0, 120], [600, 410], [1200, 380], [1800, 240], [2400, 170], [3000, 90], [3600, 64], [4200, 30], [4800, 12], [5400, 9]],
            average_conversion_time: 1720,
            median_conversion_time: 1490,
          }}
          onPointClick={pick}
        />
      </Card>
      <Card name="Conversion over time">
        <FunnelTrendChart
          {...time}
          title="Conversion over time"
          interval="day"
          results={[
            {
              ...trend('Conversion', 4, month, 38),
              reached_from_step_count: month.map(() => 400),
              reached_to_step_count: month.map((_, i) => 150 + i),
            },
          ]}
        />
      </Card>
      <Card name="Retention" wide>
        <RetentionTable {...time} title="Retention" interval="day" results={retention(22).slice(10)} onPointClick={({ cohort, period, count }) => pick({ cohort, period, count })} />
      </Card>
      <Card name="Retention curves">
        <RetentionCurves {...time} computedAt="2026-12-15T11:00:00Z" title="Retention curves" interval="day" results={retention(14).slice(0, 6)} />
      </Card>
      <Card name="Retention by group">
        <RetentionCurves
          {...time}
          title="Retention by group"
          interval="day"
          results={[...retention(10, 'Mobile'), ...retention(10, 'Desktop')]}
        />
      </Card>
      <Card name="Paths" wide>
        <PathsChart title="Paths" results={paths} onPointClick={({ kind }) => pick({ kind })} />
      </Card>
      <Card name="Stickiness">
        <StickinessChart title="Stickiness" interval="day" results={[stickiness('Pageview', 0), stickiness('Sign up', 1)]} />
      </Card>
      <Card name="Lifecycle">
        <LifecycleChart {...time} title="Lifecycle" interval="day" results={lifecycle(month.slice(-14))} />
      </Card>
    </>
  )
}

const LONG = 'A very long event name that somebody typed without thinking about the width of a chart, version 2'

function flat(value: number | null, count = 12): TrendResult {
  return { label: 'Pageview', data: days(count).map(() => value), days: days(count), count: (value ?? 0) * count, order: 0 }
}

function hours(start: string, count: number): string[] {
  return Array.from({ length: count }, (_, i) => new Date(Date.parse(start) + i * 3600_000).toISOString())
}

function Edges() {
  const line = { ...time, interval: 'day' as const }
  const gaps = trend('With gaps', 1, days(20), 100)
  gaps.data = gaps.data.map((value, i) => (i % 7 === 3 || i === 10 || i === 12 ? null : value))
  return (
    <>
      <Card name="No data">
        <TimeSeriesChart {...line} title="No data" results={[]} height={160} />
      </Card>
      <Card name="One point">
        <TimeSeriesChart {...line} title="One point" results={[flat(42, 1)]} height={200} />
      </Card>
      <Card name="All zero">
        <TimeSeriesChart {...line} title="All zero" results={[flat(0)]} height={200} />
      </Card>
      <Card name="Negative">
        <TimeSeriesChart
          {...line}
          title="Negative"
          height={220}
          display="bar"
          results={[{ ...flat(0), data: [5, -3, 8, -12, 4, 0, 6, -2, 9, 3, -7, 2] }]}
        />
      </Card>
      <Card name="Huge numbers">
        <TimeSeriesChart {...line} title="Huge numbers" height={220} results={[{ ...flat(0), data: days(12).map((_, i) => 1.7e15 * (i + 1) ** 2) }]} />
      </Card>
      <Card name="Tiny numbers">
        <TimeSeriesChart {...line} title="Tiny numbers" height={220} results={[{ ...flat(0), data: days(12).map((_, i) => 0.000012 * (i + 1)) }]} />
      </Card>
      <Card name="Gaps">
        <TimeSeriesChart {...line} title="Gaps" height={220} results={[gaps]} />
      </Card>
      <Card name="Log with zeros">
        <TimeSeriesChart {...line} title="Log with zeros" log height={220} results={[{ ...flat(0), data: [0, 3, 20, 0, 400, 9000, 80, -4, 5, 70, 1200, 4] }]} />
      </Card>
      <Card name="Clock goes back">
        <TimeSeriesChart
          timezone="America/New_York"
          title="Clock goes back"
          interval="hour"
          height={220}
          results={[trend('Pageview', 3, hours('2026-11-01T04:00:00Z', 25), 50)]}
        />
      </Card>
      <Card name="Clock goes forward">
        <TimeSeriesChart
          timezone="Europe/Berlin"
          title="Clock goes forward"
          interval="hour"
          height={220}
          results={[trend('Pageview', 3, hours('2026-03-28T23:00:00Z', 23), 50)]}
        />
      </Card>
      <Card name="Durations">
        <TimeSeriesChart {...line} title="Durations" height={220} format={{ kind: 'duration' }} results={[trend('Session length', 8, days(20), 2400)]} />
      </Card>
      <Card name="Minutes">
        <TimeSeriesChart
          timezone="Europe/Berlin"
          title="Minutes"
          interval="minute"
          height={220}
          results={[trend('Pageview', 3, Array.from({ length: 2880 }, (_, i) => new Date(Date.parse('2026-12-20T00:00:00Z') + i * 60_000).toISOString()), 50)]}
        />
      </Card>
      <Card name="Long names">
        <TimeSeriesChart {...line} title="Long names" height={220} results={[trend(LONG, 1, days(20)), trend(`${LONG}, again`, 2, days(20), 500, { order: 1 })]} />
      </Card>
      <Card name="Long names in bars">
        <BarChart title="Long names in bars" height={220} results={[1, 2, 3, 4].map((i) => trend('x', i, days(9), 1000 / i, { breakdown_value: `${i} ${LONG}` }))} />
      </Card>
      <Card name="Negative bars">
        <BarChart title="Negative bars" height={220} results={[340, -120, 80, -410].map((value, i) => ({ ...flat(0), aggregated_value: value, breakdown_value: `Region ${i + 1}` }))} />
      </Card>
      <Card name="Many vertical bars">
        <BarChart title="Many vertical bars" orientation="vertical" height={260} results={byBrowser(50, days(9))} />
      </Card>
      <Card name="500 series" wide>
        <TimeSeriesChart {...line} title="500 series" results={byBrowser(500, days(60, '2026-10-20'))} />
      </Card>
      <Card name="Fifty bars per period">
        <TimeSeriesChart {...line} title="Fifty bars per period" display="bar" stacked results={byBrowser(50, days(365, '2025-12-23'))} />
      </Card>
      <Card name="One slice">
        <PieChart title="One slice" donut height={220} results={[trend('x', 1, days(9), 100, { breakdown_value: 'Only value' })]} />
      </Card>
      <Card name="Number from zero">
        <SingleNumber title="Number from zero" value={1284} previous={0} />
      </Card>
      <Card name="Huge number">
        <SingleNumber title="Huge number" value={123456789012345} previous={null} format={{ kind: 'currency', currency: 'JPY' }} />
      </Card>
      <Card name="Funnel with nobody left">
        <FunnelChart title="Funnel with nobody left" height={240} results={funnel([500, 3, 0])} />
      </Card>
      <Card name="Funnel with ten breakdown values">
        <FunnelChart
          title="Funnel with ten breakdown values"
          height={240}
          results={Array.from({ length: 10 }, (_, i) => funnel([1000 - i * 80, 500 - i * 45, 200 - i * 15], `Value ${i + 1}`))}
        />
      </Card>
    </>
  )
}

/** Twenty charts of fifty series with a year of days each. */
function Dashboard() {
  const year = days(365, '2025-12-23')
  const [results] = useState(() => Array.from({ length: 20 }, () => byBrowser(50, year)))
  return results.map((result, i) => (
    <Card key={i} name={`Chart ${i + 1}`}>
      <TimeSeriesChart {...time} title={`Chart ${i + 1}`} results={result} interval="day" />
    </Card>
  ))
}

/** Results as PostHog returns them: comparisons, custom brackets, labels that hold the breakdown value. */
function Shapes() {
  const tag = (steps: FunnelStep[], compare_label: 'current' | 'previous') =>
    steps.map((step) => ({ ...step, compare_label }))
  const flat = [...tag(funnel([12840, 6120, 3980]), 'current'), ...tag(funnel([10200, 4300, 2100]), 'previous')]
  const nested = [
    tag(funnel([6400, 3600, 2500], 'Chrome'), 'current'),
    tag(funnel([4200, 1700, 1100], 'Safari'), 'current'),
    tag(funnel([5900, 2700, 1300], 'Chrome'), 'previous'),
    tag(funnel([3100, 1600, 800], 'Safari'), 'previous'),
  ]
  const bins = (counts: number[]) => counts.map((count, i): [number, number] => [i * 600, count])
  const named = ['Chrome', 'Safari', BREAKDOWN_OTHER].flatMap((value, i) => [
    trend(`$pageview - ${value}`, i + 1, month, 1500 - i * 400, { breakdown_value: value }),
    trend(`sign up - ${value}`, i + 5, month, 500 - i * 120, { breakdown_value: value, order: 1, custom_name: 'Registered' }),
  ])
  const brackets = ['Day 0', 'Day 1-3', 'Day 4-10', 'Day 11-30']
  const bracketed = days(12, '2026-11-20', 2).map((date, i) => ({
    date: `${date}T00:00:00+01:00`,
    label: '',
    breakdown_value: null,
    values: brackets.map((label, k) => ({ label, count: Math.round((900 + i * 13) * [1, 0.52, 0.34, 0.21][k]!) })),
  }))
  return (
    <>
      <Card name="Funnel, compared">
        <FunnelChart title="Funnel, compared" results={flat} />
      </Card>
      <Card name="Funnel, compared with breakdown">
        <FunnelChart title="Funnel, compared with breakdown" results={nested} />
      </Card>
      <Card name="Funnel down, compared">
        <FunnelChart title="Funnel down, compared" direction="down" results={nested} />
      </Card>
      <Card name="Box plot">
        <BoxPlot {...time} title="Box plot" interval="day" results={[0, 1].flatMap((series) => boxes(['Order value', 'Basket'][series]!, series, days(14)))} />
      </Card>
      <Card name="Hours of the week">
        <WeekHeatmap title="Hours of the week" result={hoursOfWeek} />
      </Card>
      <Card name="Periods by series">
        <PeriodHeatmap {...time} title="Periods by series" interval="day" results={byBrowser(6, days(10))} onPointClick={() => undefined} />
      </Card>
      <Card name="Time to convert, compared">
        <TimeToConvertChart
          title="Time to convert, compared"
          results={[
            { bins: bins([120, 410, 380, 240, 170, 90]), average_conversion_time: 1720, median_conversion_time: 1490, compare_label: 'current' },
            { bins: bins([60, 220, 410, 330, 210, 140]), average_conversion_time: 2010, median_conversion_time: 1820, compare_label: 'previous' },
          ]}
        />
      </Card>
      <Card name="Two series with breakdown">
        <TimeSeriesChart {...time} title="Two series with breakdown" results={named} interval="day" />
      </Card>
      <Card name="Two series as bars">
        <BarChart title="Two series as bars" results={named} />
      </Card>
      <Card name="Stickiness, or more">
        <StickinessChart
          title="Stickiness, or more"
          interval="day"
          results={[{ label: '$pageview', order: 0, count: 1000, days: [1, 2, 3, 4, 5], data: [1000, 610, 380, 190, 70], labels: [1, 2, 3, 4, 5].map((n) => `${n} day${n > 1 ? 's' : ''} or more`) }]}
        />
      </Card>
      <Card name="Conversion over time, no label">
        <FunnelTrendChart {...time} title="Conversion over time, no label" interval="day" results={[{ data: month.map((_, i) => 20 + (i % 9)), days: month, count: 30 }]} />
      </Card>
      <Card name="Retention with custom brackets" wide>
        <RetentionTable {...time} title="Retention with custom brackets" interval="day" results={bracketed} height={420} />
      </Card>
      <Card name="Whole numbers on the axis">
        <BarChart title="Whole numbers on the axis" orientation="vertical" format={{ kind: 'numeric', decimals: 0 }} results={byBrowser(4, month).map((one, i) => ({ ...one, aggregated_value: 2_000_000 / (i + 1) }))} />
      </Card>
      <Card name="Log scale from a power of ten">
        <TimeSeriesChart {...time} title="Log scale from a power of ten" interval="day" display="bar" log results={[{ label: 'Pageview', days: days(6), count: 1152, data: [1, 10, 100, 1000, 40, 1] }]} />
      </Card>
    </>
  )
}

const views: Record<string, () => ReactNode> = { charts: Charts, edges: Edges, shapes: Shapes, dashboard: Dashboard }
const View = views[query.get('view') ?? 'charts'] ?? Charts

performance.mark('charts-start')
createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <main className="mx-auto grid max-w-7xl grid-cols-1 gap-4 p-4 lg:grid-cols-2">
      <View />
    </main>
  </StrictMode>,
)
