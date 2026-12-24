/** Rules that drop events when they arrive, in the form in which the server and PostHog keep them. */
export interface Condition {
  type: 'condition'
  field: 'event_name' | 'distinct_id'
  operator: 'exact' | 'contains'
  value: string
}
export interface Group {
  type: 'and' | 'or'
  children: FilterNode[]
}
export interface Negated {
  type: 'not'
  child: FilterNode
}
export type FilterNode = Condition | Group | Negated

export interface TestCase {
  event_name: string
  distinct_id: string
  expected_result: 'drop' | 'ingest'
}

export type FilterMode = 'disabled' | 'dry_run' | 'live'

/** What the page shows. Only a live filter is in the setting `event_filter`, which ingestion reads. */
export interface FilterForm {
  mode: FilterMode
  tree: Group
  tests: TestCase[]
}

export const MAX_CONDITIONS = 20
export const MAX_DEPTH = 5

export const EMPTY_CONDITION: Condition = { type: 'condition', field: 'event_name', operator: 'exact', value: '' }

/** Numbers go into groups, `child` into what a NOT turns around. */
export type Path = readonly (number | 'child')[]

export const isGroup = (node: FilterNode): node is Group => node.type === 'and' || node.type === 'or'

/** The same as at ingestion: a group without conditions drops nothing. */
export function drops(node: FilterNode, event: Pick<TestCase, 'event_name' | 'distinct_id'>): boolean {
  switch (node.type) {
    case 'condition':
      return node.operator === 'exact' ? event[node.field] === node.value : event[node.field].includes(node.value)
    case 'and':
      return node.children.length > 0 && node.children.every((child) => drops(child, event))
    case 'or':
      return node.children.some((child) => drops(child, event))
    case 'not':
      return !drops(node.child, event)
  }
}

export function conditionsOf(node: FilterNode): Condition[] {
  if (node.type === 'condition') return [node]
  return node.type === 'not' ? conditionsOf(node.child) : node.children.flatMap(conditionsOf)
}

/** The tree without groups that have no conditions. Null if nothing is left, which must never become "not nothing". */
export function pruned(node: FilterNode): FilterNode | null {
  if (node.type === 'condition') return node
  if (node.type === 'not') {
    const child = pruned(node.child)
    return child && { type: 'not', child }
  }
  const children = node.children.map(pruned).filter((child) => child !== null)
  return children.length === 0 ? null : { type: node.type, children }
}

/** Only a group has buttons that add something. */
export const asGroup = (node: FilterNode | null): Group =>
  node === null ? { type: 'or', children: [] } : isGroup(node) ? node : { type: 'or', children: [node] }

export function nodeAt(node: FilterNode, path: Path): FilterNode | undefined {
  const [step, ...rest] = path
  if (step === undefined) return node
  const next = step === 'child' ? (node.type === 'not' ? node.child : undefined) : isGroup(node) ? node.children[step] : undefined
  return next && nodeAt(next, rest)
}

/** `change` gets the part at `path`. Null takes it away, and a NOT goes with its part. */
export function changeAt(node: FilterNode, path: Path, change: (node: FilterNode) => FilterNode | null): FilterNode | null {
  const [step, ...rest] = path
  if (step === undefined) return change(node)
  if (step === 'child') {
    if (node.type !== 'not') return node
    const child = changeAt(node.child, rest, change)
    return child && { ...node, child }
  }
  if (!isGroup(node)) return node
  const children = node.children.flatMap((child, index) => (index === step ? (changeAt(child, rest, change) ?? []) : [child]))
  return { ...node, children }
}

const startsWith = (path: Path, start: Path) => start.every((step, index) => path[index] === step)

/** How deep the parts below a part go: 0 for a condition. */
const height = (node: FilterNode): number => {
  if (node.type === 'condition') return 0
  if (node.type === 'not') return 1 + height(node.child)
  return 1 + Math.max(0, ...node.children.map(height))
}

/** Takes the part at `from` into the group at `group`, before the part that is at `index` now. The tree itself if that is not possible. */
export function movePart(tree: Group, from: Path, group: Path, index: number): Group {
  const part = nodeAt(tree, from)
  const target = nodeAt(tree, group)
  if (!part || !target || !isGroup(target) || from.length === 0 || startsWith(group, from)) return tree
  if (group.length + 1 + height(part) > MAX_DEPTH) return tree
  const own = { ...EMPTY_CONDITION }
  // A placeholder first, so that the paths stay true while both ends change.
  const without = changeAt(tree, from, () => own)
  const inserted =
    without && changeAt(without, group, (node) => (isGroup(node) ? { ...node, children: node.children.toSpliced(index, 0, part) } : node))
  const clean = inserted && remove(inserted, own)
  return clean && isGroup(clean) ? clean : tree
}

function remove(node: FilterNode, gone: FilterNode): FilterNode | null {
  if (node === gone) return null
  if (node.type === 'condition') return node
  if (node.type === 'not') {
    const child = remove(node.child, gone)
    return child && { ...node, child }
  }
  return { ...node, children: node.children.map((child) => remove(child, gone)).filter((child) => child !== null) }
}

const FIELDS = { event_name: 'event name', distinct_id: 'distinct ID' }

export const describeCondition = ({ field, operator, value }: Condition) =>
  `${FIELDS[field]} ${operator === 'exact' ? '=' : 'contains'} "${value}"`

/** One line for each part, those of a group further in. */
export function toText(node: FilterNode, indent = ''): string {
  if (node.type === 'condition') return `${indent}${describeCondition(node)}`
  if (node.type === 'not') return `${indent}NOT\n${toText(node.child, `${indent}  `)}`
  return [`${indent}${node.type === 'and' ? 'ALL of' : 'ANY of'}`, ...node.children.map((child) => toText(child, `${indent}  `))].join('\n')
}

/** Why the filter cannot be saved as it is. */
export function problemOf({ mode, tree }: FilterForm): string | undefined {
  const all = conditionsOf(tree)
  if (all.some(({ value }) => value.trim() === '')) return 'Give each condition a value'
  if (all.length > MAX_CONDITIONS) return `Use at most ${MAX_CONDITIONS} conditions`
  if (mode !== 'disabled' && all.length === 0) return 'Add at least one condition'
  return undefined
}

export const isPassed = (tree: FilterNode, test: TestCase) => drops(tree, test) === (test.expected_result === 'drop')

// --- As the environment has it --------------------------------------------------------

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null

function readNode(value: unknown): FilterNode | null {
  if (!isObject(value)) return null
  const { type, field, operator, value: text, child, children } = value
  if (type === 'condition') {
    const isKnown = (field === 'event_name' || field === 'distinct_id') && (operator === 'exact' || operator === 'contains')
    return isKnown && typeof text === 'string' ? { type, field, operator, value: text } : null
  }
  if (type === 'not') {
    const inner = readNode(child)
    return inner && { type, child: inner }
  }
  if ((type !== 'and' && type !== 'or') || !Array.isArray(children)) return null
  const parts = children.map(readNode)
  return parts.includes(null) ? null : { type, children: parts.filter((part) => part !== null) }
}

function readTests(value: unknown): TestCase[] {
  if (!Array.isArray(value)) return []
  return value.filter(isObject).map(({ event_name, distinct_id, expected_result }) => ({
    event_name: typeof event_name === 'string' ? event_name : '',
    distinct_id: typeof distinct_id === 'string' ? distinct_id : '',
    expected_result: expected_result === 'ingest' ? 'ingest' : 'drop',
  }))
}

/** `event_filter` is what ingestion uses. `event_filter_draft` is only for this page. */
export function readForm(settings: Record<string, unknown>): FilterForm {
  const draft = isObject(settings.event_filter_draft) ? settings.event_filter_draft : {}
  const tests = readTests(draft.test_cases)
  const live = readNode(settings.event_filter)
  if (live) return { mode: 'live', tree: asGroup(live), tests }
  return { mode: draft.mode === 'dry_run' ? 'dry_run' : 'disabled', tree: asGroup(readNode(draft.filter)), tests }
}

/** The change of the settings. A filter that fails its tests does not go live, as in PostHog. */
export function toSettings({ mode, tree, tests }: FilterForm): { event_filter: FilterNode | null; event_filter_draft: unknown } {
  const filter = pruned(tree)
  return {
    event_filter: mode === 'live' ? filter : null,
    event_filter_draft: { mode, filter, test_cases: tests },
  }
}

/** Live becomes a dry run as long as a test fails. */
export const modeToSave = ({ mode, tree, tests }: FilterForm): FilterMode =>
  mode === 'live' && !tests.every((test) => isPassed(tree, test)) ? 'dry_run' : mode
