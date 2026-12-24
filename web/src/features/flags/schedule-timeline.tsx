import { plural } from '@/lib/format'
import { toLocalInput } from '@/lib/zoned'

import { isStepAt, type Occurrence } from './schedule-plan'

const [WIDTH, HEIGHT] = [600, 140]
const LEFT = 34
const RIGHT = 586
const TOP = 28
const BOTTOM = 116
const yOf = (share: number) => TOP + ((100 - share) * (BOTTOM - TOP)) / 100

const timeOf = (at: Date, timeZone: string) => toLocalInput(at, timeZone).replace('T', ' ')

function describe({ change, active, added, rollout, variants }: Occurrence): string {
  if (change.payload.operation === 'update_status') return active ? 'enabled' : 'disabled'
  if (change.payload.operation === 'update_variants') return `switch to ${plural(variants ?? 0, 'variant')}`
  const text = `add a condition at ${added ?? 100}% rollout`
  return rollout !== null && added !== null && added < rollout ? `${text}, no change from the ${rollout}% the flag already serves` : text
}
const tagOf = ({ change, active, variants }: Occurrence) =>
  change.payload.operation === 'update_status' ? (active ? 'On' : 'Off') : change.payload.operation === 'update_variants' ? plural(variants ?? 0, 'variant') : 'Condition'

function relative(at: Date, now: number): string {
  const minutes = Math.floor((at.getTime() - now) / 60_000)
  if (minutes <= 0) return 'now'
  if (minutes < 60) return `in ${minutes}m`
  return minutes < 48 * 60 ? `in ${Math.floor(minutes / 60)}h` : `in ${Math.floor(minutes / 1440)}d`
}

interface TimelineProps {
  occurrences: Occurrence[]
  /** Share that the flag reaches now. */
  rollout: number | null
  timeZone: string
}

/** What the plan does with the flag: the rollout as steps, and marks for all other changes. */
export function ScheduleTimeline({ occurrences, rollout, timeZone }: TimelineProps) {
  const [first] = occurrences
  if (!first) return null
  const say = (one: Occurrence) => `${describe(one)} on ${timeOf(one.at, timeZone)}`
  if (occurrences.length === 1) return <p className="text-muted">Next: {say(first)}</p>
  const now = Date.now()
  const end = occurrences.at(-1)?.at.getTime() ?? now
  const xOf = (at: Date) => LEFT + Math.min(1, Math.max(0, (at.getTime() - now) / Math.max(1, end - now))) * (RIGHT - LEFT)
  let path = rollout === null ? '' : `M ${LEFT} ${yOf(rollout)}`
  for (const one of occurrences) {
    if (one.rollout === null) continue
    path += path === '' ? `M ${xOf(one.at)} ${yOf(one.rollout)}` : ` H ${xOf(one.at)} V ${yOf(one.rollout)}`
  }
  if (path !== '') path += ` H ${RIGHT}`
  let lastLabel = -Infinity
  let lastTime = -Infinity
  let lane = 0
  const anchorOf = (x: number) => (x > RIGHT - 40 ? 'end' : x < LEFT + 40 ? 'start' : 'middle')
  return (
    <div tabIndex={0} role="group" aria-label="Scrollable schedule timeline" className="overflow-x-auto rounded-lg border border-line bg-surface p-3">
      <svg
        viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
        className="w-full max-w-4xl"
        style={{ minWidth: WIDTH }}
        role="img"
        aria-label={`Timeline of ${occurrences.length} upcoming scheduled changes: ${occurrences.map(say).join(', then ')}`}
      >
        {[0, 50, 100].map((share) => (
          <g key={share}>
            <line x1={LEFT} x2={RIGHT} y1={yOf(share)} y2={yOf(share)} className="stroke-line" strokeWidth={share === 0 ? 1 : 0.5} />
            <text x={LEFT - 4} y={yOf(share) + 3} textAnchor="end" fontSize={9} className="fill-muted">
              {share}%
            </text>
          </g>
        ))}
        {path !== '' && <path d={path} fill="none" strokeWidth={2} className="stroke-accent" />}
        {occurrences.map((one, index) => {
          const x = xOf(one.at)
          const isStep = isStepAt(one)
          lane = x - lastLabel < 50 ? (lane + 1) % 2 : 0
          lastLabel = x
          const showTime = x - lastTime >= 40
          if (showTime) lastTime = x
          const y = isStep ? yOf(one.rollout ?? 0) - 6 : TOP - 8 - lane * 10
          return (
            <g key={index}>
              <title>{say(one)}</title>
              {!isStep && <line x1={x} x2={x} y1={TOP - 5} y2={BOTTOM} strokeDasharray="2 3" className="stroke-muted" strokeWidth={1} />}
              <circle cx={x} cy={isStep ? yOf(one.rollout ?? 0) : BOTTOM} r={3} className="fill-accent" />
              <text x={x} y={y} textAnchor={anchorOf(x)} fontSize={9} className="fill-text">
                {isStep ? `${one.added !== null && one.added < (one.rollout ?? 0) ? 'still ' : ''}${one.rollout}%` : tagOf(one)}
              </text>
              {showTime && (
                <text x={x} y={HEIGHT - 8} textAnchor={anchorOf(x)} fontSize={9} className="fill-muted">
                  {relative(one.at, now)}
                </text>
              )}
            </g>
          )
        })}
      </svg>
    </div>
  )
}
