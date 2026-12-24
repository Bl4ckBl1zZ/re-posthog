import { type AnyMetric, type Experiment, type ExperimentChange, type Role, type SharedLink } from './api'

/** A metric in its place: the own ones and the shared ones of a section are one list for people. */
export interface Placed {
  metric: AnyMetric
  uuid: string | undefined
  /** For `key` of React: metrics from before had no id. */
  key: string
  role: Role
  /** Its place in the own metrics, or the link to a shared one. */
  from: { own: number } | { link: SharedLink }
}

export const isShared = (placed: Placed): placed is Placed & { from: { link: SharedLink } } => 'link' in placed.from

const FIELD = { primary: 'metrics', secondary: 'metrics_secondary' } as const
const ORDER = { primary: 'primary_metrics_ordered_uuids', secondary: 'secondary_metrics_ordered_uuids' } as const

export const otherRole = (role: Role): Role => (role === 'primary' ? 'secondary' : 'primary')

/** The metrics of a section in the order that people gave them. Those without a place come last. */
export function placedMetrics(experiment: Experiment, role: Role): Placed[] {
  const own = experiment[FIELD[role]].map((metric, index): Placed => ({ metric, uuid: metric.uuid, key: metric.uuid ?? `own ${index}`, role, from: { own: index } }))
  const linked = experiment.saved_metrics
    .filter(({ metadata }) => metadata.type === role)
    .map((link): Placed => ({
      metric: { ...link.query, name: link.name },
      uuid: link.query.uuid,
      // Several links can lead to copies with the same id.
      key: `shared ${link.id}`,
      role,
      from: { link },
    }))
  const order = experiment[ORDER[role]] ?? []
  const place = ({ uuid }: Placed) => {
    const found = uuid === undefined ? -1 : order.indexOf(uuid)
    return found === -1 ? order.length : found
  }
  return [...own, ...linked].toSorted((a, b) => place(a) - place(b))
}

export function orderChange(role: Role, placed: readonly Placed[]): ExperimentChange {
  const uuids = placed.flatMap(({ uuid }) => uuid ?? [])
  return role === 'primary' ? { primary_metrics_ordered_uuids: uuids } : { secondary_metrics_ordered_uuids: uuids }
}

const linksOf = (experiment: Experiment) => experiment.saved_metrics.map(({ saved_metric: id, metadata }) => ({ id, metadata }))
const ownOf = (experiment: Experiment, role: Role): AnyMetric[] => experiment[FIELD[role]]

const setOwn = (role: Role, metrics: AnyMetric[]): ExperimentChange => (role === 'primary' ? { metrics } : { metrics_secondary: metrics })

/** With another metric in this place, or a new one at the end. */
export const withMetric = (experiment: Experiment, role: Role, metric: AnyMetric, at?: number): ExperimentChange => {
  const own = ownOf(experiment, role)
  return setOwn(role, at === undefined ? [...own, metric] : own.with(at, metric))
}

export const withShared = (experiment: Experiment, role: Role, ids: readonly number[]): ExperimentChange => ({
  saved_metrics_ids: [...linksOf(experiment), ...ids.map((id) => ({ id, metadata: { type: role } }))],
})

export function without(experiment: Experiment, placed: Placed): ExperimentChange {
  if ('own' in placed.from) return setOwn(placed.role, ownOf(experiment, placed.role).toSpliced(placed.from.own, 1))
  const { saved_metric: gone } = placed.from.link
  return { saved_metrics_ids: linksOf(experiment).filter(({ id }) => id !== gone) }
}

/** From the primary ones to the secondary ones or back, at the end of the list there. */
export function toOtherSection(experiment: Experiment, placed: Placed): ExperimentChange {
  const target = otherRole(placed.role)
  const orders = {
    ...orderChange(
      placed.role,
      placedMetrics(experiment, placed.role).filter(({ key }) => key !== placed.key),
    ),
    ...orderChange(target, [...placedMetrics(experiment, target), placed]),
  }
  if (isShared(placed)) {
    const { saved_metric: moved } = placed.from.link
    return { ...orders, saved_metrics_ids: linksOf(experiment).map((link) => (link.id === moved ? { id: moved, metadata: { type: target } } : link)) }
  }
  return { ...orders, ...without(experiment, placed), ...withMetric(experiment, target, placed.metric) }
}

/** One of the list to another place in it. */
export function moved(list: readonly Placed[], from: number, to: number): Placed[] {
  const one = list[from]
  return one === undefined || to < 0 || to >= list.length ? [...list] : list.toSpliced(from, 1).toSpliced(to, 0, one)
}
