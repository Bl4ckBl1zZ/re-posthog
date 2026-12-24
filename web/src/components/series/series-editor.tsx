import { ArrowDown, ArrowUp, Combine, Copy, Ellipsis, Filter, GripVertical, Pencil, Plus, Trash2, X } from 'lucide-react'
import { type DragEvent, type ReactNode, useRef, useState } from 'react'

import { cx } from '@/lib/cx'

import { Button, IconButton } from '../button'
import { Combobox } from '../combobox'
import { Input } from '../field'
import { Menu, MenuItem, MenuSeparator } from '../menu'
import { INSIGHT_TYPES, PropertyFilterEditor } from '../property-filter'
import { useGroupTypes } from '../property-filter/api'
import type { PropertyFilter } from '../property-filter/filter'
import { KeyPicker } from '../property-filter/key-picker'
import { type Entity, EventPicker } from './event-picker'
import {
  type ActionsNode,
  combine,
  eventNamesOf,
  type EventsNode,
  isEditableSeries,
  isEventGroup,
  isMeasured,
  mathOptions,
  type MathSet,
  mathValue,
  type MeasuredNode,
  seriesLetter,
  seriesName,
  type SeriesNode,
  withEvents,
  withMath,
  withMeasure,
} from './series'

interface SeriesEditorProps {
  teamId: number
  series: readonly SeriesNode[]
  onChange: (series: SeriesNode[]) => void
  /** What can be counted. Funnels ask when a step counts instead. */
  math?: MathSet
  /** `1, 2, 3` for steps in an order, instead of `A, B, C`. */
  numbered?: boolean
  max?: number
  /** At least this many stay. */
  min?: number
  addLabel?: string
  /** Several events can be one series. */
  canCombine?: boolean
  /** More settings of a series, below its event. `change` replaces the series. */
  extra?: (node: SeriesNode, index: number, change: (node: SeriesNode) => void) => ReactNode
}

/** Edits the `series` of a query: events or actions, what is counted, filters and names. */
export function SeriesEditor({
  teamId,
  series,
  onChange,
  math = 'trends',
  numbered = false,
  max = 26,
  min = 1,
  addLabel = 'Add series',
  canCombine = false,
  extra,
}: SeriesEditorProps) {
  const [adding, setAdding] = useState(false)
  const [dragged, setDragged] = useState<number | null>(null)
  // Rows have no id of their own. Without these, what is open would stay at its place when rows move.
  const nextKey = useRef(0)
  const [keys, setKeys] = useState<number[]>([])
  const shown = keys.slice(0, series.length)
  for (let key = -1; shown.length < series.length; key--) if (!shown.includes(key)) shown.push(key)
  const change = (next: SeriesNode[], nextKeys: number[]) => {
    setKeys(nextKeys)
    onChange(next)
  }
  const newKey = () => ++nextKey.current
  const move = (from: number, to: number) => {
    const node = series[from]
    const key = shown[from]
    if (!node || key === undefined) return
    change(series.toSpliced(from, 1).toSpliced(to, 0, node), shown.toSpliced(from, 1).toSpliced(to, 0, key))
  }
  return (
    <div className="flex min-w-0 flex-col items-start gap-2">
      <ol className="flex w-full flex-col gap-2">
        {series.map((node, index) => (
          <SeriesRow
            key={shown[index]}
            teamId={teamId}
            node={node}
            mark={numbered ? String(index + 1) : seriesLetter(index)}
            math={math}
            canCombine={canCombine}
            extra={extra?.(node, index, (next) => onChange(series.with(index, next)))}
            onChange={(next) => onChange(series.with(index, next))}
            onDuplicate={
              series.length < max
                ? () => change(series.toSpliced(index + 1, 0, node), shown.toSpliced(index + 1, 0, newKey()))
                : undefined
            }
            onRemove={
              series.length > min ? () => change(series.toSpliced(index, 1), shown.toSpliced(index, 1)) : undefined
            }
            onUp={index > 0 ? () => move(index, index - 1) : undefined}
            onDown={index < series.length - 1 ? () => move(index, index + 1) : undefined}
            isDragged={dragged === index}
            drag={
              series.length < 2
                ? undefined
                : {
                    onDragStart: (event) => {
                      event.dataTransfer.effectAllowed = 'move'
                      event.dataTransfer.setData('text/plain', seriesName(node))
                      const row = event.currentTarget.closest('li')
                      if (row) event.dataTransfer.setDragImage(row, 0, 0)
                      setDragged(index)
                    },
                    onDragEnd: () => setDragged(null),
                  }
            }
            // The rows change places while one is over another, as they will stay when it is let go.
            onDragOver={(event) => {
              if (dragged === null) return
              event.preventDefault()
              if (dragged === index || !isPastMiddle(event, dragged < index)) return
              move(dragged, index)
              setDragged(index)
            }}
          />
        ))}
      </ol>
      {adding ? (
        <div className="w-full max-w-72">
          <EventPicker
            teamId={teamId}
            value={null}
            defaultOpen
            withShortcuts
            onChange={(entity) => {
              const node = withEntity({ kind: 'EventsNode', event: null }, entity)
              change([...series, math === 'stickiness' ? withMath(node, 'dau') : node], [...shown, newKey()])
              setAdding(false)
            }}
          />
        </div>
      ) : (
        series.length < max && (
          <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => setAdding(true)}>
            {addLabel}
          </Button>
        )
      )}
    </div>
  )
}

/** Rows can have different heights. Changing places before the middle would change them back at once. */
function isPastMiddle(event: DragEvent, isDown: boolean): boolean {
  const { top, height } = event.currentTarget.getBoundingClientRect()
  return isDown ? event.clientY > top + height / 2 : event.clientY < top + height / 2
}

/** Another event with the same measure and filters. A page or a clicked text brings the filter for it along. */
function withEntity(before: EventsNode | ActionsNode, entity: Entity): EventsNode | ActionsNode {
  const added = entity.type === 'event' ? (entity.properties ?? []) : []
  const others = (before.properties ?? []).filter((filter) => !added.some((one) => one.type === filter.type && one.key === filter.key))
  const node = added.length > 0 ? { ...before, properties: [...others, ...added] } : before
  const { kind: _kind, name: _name, ...rest } = node
  const { event: _event, id: _id, ...kept } = { event: undefined, id: undefined, ...rest }
  return entity.type === 'action'
    ? { ...kept, kind: 'ActionsNode', id: entity.id, name: entity.name }
    : { ...kept, kind: 'EventsNode', event: entity.event }
}

interface SeriesRowProps {
  teamId: number
  node: SeriesNode
  mark: string
  math: MathSet
  canCombine: boolean
  extra: ReactNode
  onChange: (node: SeriesNode) => void
  onDuplicate: (() => void) | undefined
  onRemove: (() => void) | undefined
  onUp: (() => void) | undefined
  onDown: (() => void) | undefined
  isDragged: boolean
  /** For the handle. Missing when there is nothing to change places with. */
  drag: { onDragStart: (event: DragEvent) => void; onDragEnd: () => void } | undefined
  onDragOver: (event: DragEvent) => void
}

function SeriesRow({
  teamId,
  node,
  mark,
  math,
  canCombine,
  extra,
  onChange,
  onDuplicate,
  onRemove,
  onUp,
  onDown,
  isDragged,
  drag,
  onDragOver,
}: SeriesRowProps) {
  const [naming, setNaming] = useState(false)
  const [filtering, setFiltering] = useState(false)
  const [combining, setCombining] = useState(false)
  const name = seriesName(node)
  const editable = isEditableSeries(node)
  const group = isEventGroup(node) ? node : null
  const filters = isMeasured(node) ? (node.properties ?? []) : []
  const setFilters = (properties: PropertyFilter[]) => isMeasured(node) && onChange(withFilters(node, properties))
  const rename = (text: string) => {
    const { custom_name: _before, ...rest } = node
    onChange(text.trim() === '' ? rest : { ...rest, custom_name: text })
  }
  return (
    <li
      aria-label={`${mark}: ${name}`}
      onDragOver={onDragOver}
      className={cx('flex w-full flex-col gap-2 rounded-md border border-line bg-surface p-2', isDragged && 'opacity-50')}
    >
      <div className="flex items-start gap-2">
        <span
          aria-hidden
          {...(drag && { ...drag, draggable: true, title: 'Drag to change the order' })}
          className={cx('group/mark mt-1 flex h-6 shrink-0 items-center text-xs font-medium', drag && 'cursor-grab')}
        >
          {drag && <GripVertical size={12} className="-ml-1 text-muted opacity-50 group-hover/mark:opacity-100" />}
          <span className="flex size-6 items-center justify-center rounded-sm bg-sunken">{mark}</span>
        </span>
        {editable ? (
          <div className="flex min-w-0 flex-1 flex-col gap-1.5 sm:flex-row sm:flex-wrap">
            <div className="w-full min-w-0 sm:w-64">
              <EventPicker
                teamId={teamId}
                aria-label={`Event or action of ${mark}`}
                value={toEntity(node)}
                withShortcuts
                onChange={(entity) => {
                  onChange(withEntity(node, entity))
                  if (entity.type === 'event' && entity.properties) setFiltering(true)
                }}
              />
            </div>
            {math !== 'none' && <Measure teamId={teamId} node={node} mark={mark} math={math} onChange={onChange} />}
          </div>
        ) : group ? (
          <div className="flex min-w-0 flex-1 flex-col gap-1.5">
            <ul aria-label={`Events of ${mark}`} className="flex flex-col gap-1.5">
              {group.nodes.map((one, index) => (
                <GroupMember
                  key={index}
                  teamId={teamId}
                  node={one}
                  mark={`event ${index + 1} of ${mark}`}
                  isFirst={index === 0}
                  onChange={(next) => onChange(withEvents(group, group.nodes.with(index, next)))}
                  onRemove={() => onChange(withEvents(group, group.nodes.toSpliced(index, 1)))}
                />
              ))}
            </ul>
            {math !== 'none' && (
              <div className="flex flex-col gap-1.5 sm:flex-row sm:flex-wrap">
                <Measure teamId={teamId} node={group} mark={mark} math={math} onChange={onChange} />
              </div>
            )}
          </div>
        ) : (
          <span className="flex min-h-8 min-w-0 flex-1 items-center wrap-anywhere text-muted">{name}</span>
        )}
        {editable && (
          <IconButton
            label={`Filter ${mark}`}
            aria-expanded={filtering || filters.length > 0}
            icon={<Filter size={14} className={filters.length > 0 ? 'text-accent' : undefined} aria-hidden />}
            onClick={() => setFiltering(!filtering)}
          />
        )}
        <Menu trigger={<IconButton label={`More for ${mark}`} icon={<Ellipsis size={14} aria-hidden />} />}>
          <MenuItem icon={<Pencil size={14} aria-hidden />} onSelect={() => setNaming(true)}>
            Rename
          </MenuItem>
          {canCombine && isMeasured(node) && (
            <MenuItem icon={<Combine size={14} aria-hidden />} onSelect={() => setCombining(true)}>
              Combine with another event
            </MenuItem>
          )}
          {onDuplicate && (
            <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={onDuplicate}>
              Duplicate
            </MenuItem>
          )}
          {onUp && (
            <MenuItem icon={<ArrowUp size={14} aria-hidden />} onSelect={onUp}>
              Move up
            </MenuItem>
          )}
          {onDown && (
            <MenuItem icon={<ArrowDown size={14} aria-hidden />} onSelect={onDown}>
              Move down
            </MenuItem>
          )}
          {onRemove && (
            <>
              <MenuSeparator />
              <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={onRemove}>
                Remove
              </MenuItem>
            </>
          )}
        </Menu>
      </div>
      {isMeasured(node) && (combining || (group && canCombine)) && (
        <div className="ml-8">
          {combining ? (
            <div className="max-w-64">
              <EventPicker
                teamId={teamId}
                aria-label={`Another event for ${mark}`}
                value={null}
                onlyNamed
                defaultOpen
                onChange={(entity) => {
                  onChange(combine(node, withEntity({ kind: 'EventsNode', event: null }, entity)))
                  setCombining(false)
                }}
              />
            </div>
          ) : (
            <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => setCombining(true)}>
              Or another event
            </Button>
          )}
        </div>
      )}
      {(naming || node.custom_name) && (
        <div className="ml-8 max-w-64">
          <Input
            aria-label={`Name of ${mark}`}
            placeholder="Name in the chart"
            autoFocus={naming}
            value={node.custom_name ?? ''}
            onValueChange={rename}
            onBlur={() => setNaming(false)}
          />
        </div>
      )}
      {(editable && filtering) || filters.length > 0 ? (
        <div className="sm:ml-8">
          <PropertyFilterEditor teamId={teamId} types={INSIGHT_TYPES} eventNames={eventNamesOf(node)} filters={filters} onChange={setFilters} />
        </div>
      ) : null}
      {extra && <div className="ml-8">{extra}</div>}
    </li>
  )
}

function withFilters<N extends MeasuredNode>(node: N, properties: PropertyFilter[]): N {
  const { properties: _before, ...rest } = node
  return (properties.length === 0 ? rest : { ...rest, properties }) as N
}

interface GroupMemberProps {
  teamId: number
  node: EventsNode | ActionsNode
  mark: string
  isFirst: boolean
  onChange: (node: EventsNode | ActionsNode) => void
  onRemove: () => void
}

/** One of several events that count as one series, with filters of its own. */
function GroupMember({ teamId, node, mark, isFirst, onChange, onRemove }: GroupMemberProps) {
  const [filtering, setFiltering] = useState(false)
  const filters = node.properties ?? []
  return (
    <li className="flex flex-col gap-1.5">
      {!isFirst && <span className="text-xs text-muted">or</span>}
      <div className="flex items-start gap-1">
        <div className="min-w-0 flex-1 sm:max-w-64">
          <EventPicker
            teamId={teamId}
            aria-label={`Event or action: ${mark}`}
            onlyNamed
            value={toEntity(node)}
            onChange={(entity) => onChange(withEntity(node, entity))}
          />
        </div>
        <IconButton
          label={`Filter ${mark}`}
          aria-expanded={filtering || filters.length > 0}
          icon={<Filter size={14} className={filters.length > 0 ? 'text-accent' : undefined} aria-hidden />}
          onClick={() => setFiltering(!filtering)}
        />
        <IconButton label={`Remove ${mark}`} icon={<X size={14} aria-hidden />} onClick={onRemove} />
      </div>
      {(filtering || filters.length > 0) && (
        <PropertyFilterEditor teamId={teamId} types={INSIGHT_TYPES} eventNames={eventNamesOf(node)} filters={filters} onChange={(next) => onChange(withFilters(node, next))} />
      )}
    </li>
  )
}

const toEntity = (node: EventsNode | ActionsNode): Entity =>
  node.kind === 'ActionsNode'
    ? { type: 'action', id: node.id, name: node.name ?? `Action ${node.id}` }
    : { type: 'event', event: node.event }

interface MeasureProps {
  teamId: number
  node: MeasuredNode
  mark: string
  math: MathSet
  onChange: (node: SeriesNode) => void
}

/** What is counted, and the property or expression that it needs. */
function Measure({ teamId, node, mark, math, onChange }: MeasureProps) {
  const groupTypes = useGroupTypes(teamId)
  const groups = (groupTypes.data ?? []).map((group) => ({
    index: group.group_type_index,
    plural: group.name_plural ?? group.group_type,
  }))
  const options = mathOptions(math, groups)
  const value = mathValue(node)
  const chosen = options.find((option) => option.value === value)
  const source = node.math_property_type === 'person_properties' ? 'person' : node.math_property_type === 'session_properties' ? 'session' : 'event'
  return (
    <>
      <div className="w-full min-w-0 sm:w-52">
        <Combobox
          aria-label={`${math === 'funnel' ? 'When' : 'Count'} of ${mark}`}
          options={options}
          value={value}
          onChange={(next) => onChange(withMath(node, next))}
        />
      </div>
      {chosen?.needs === 'property' && (
        <div className="w-full min-w-0 sm:w-56">
          <KeyPicker
            teamId={teamId}
            types={['event', 'person', 'session']}
            onlyNumbers
            eventNames={eventNamesOf(node)}
            label={`Number for ${mark}`}
            placeholder="Property with a number"
            filter={
              node.math_property
                ? { type: source, key: node.math_property, operator: 'exact' }
                : null
            }
            onPick={({ type, key }) =>
              onChange(
                withMeasure(node, {
                  math_property: key,
                  math_property_type: type === 'person' ? 'person_properties' : type === 'session' ? 'session_properties' : 'numerical_event_properties',
                }),
              )
            }
          />
        </div>
      )}
      {chosen?.needs === 'hogql' && (
        <div className="w-full min-w-0 sm:w-72">
          <Input
            mono
            aria-label={`SQL expression for ${mark}`}
            placeholder="count(DISTINCT properties.order_id)"
            value={node.math_hogql ?? ''}
            onValueChange={(math_hogql) => onChange(withMeasure(node, { math_hogql }))}
          />
        </div>
      )}
    </>
  )
}
