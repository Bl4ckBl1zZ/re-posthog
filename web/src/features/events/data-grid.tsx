import { ArrowDown, ArrowUp, ChevronDown, ChevronRight, EllipsisVertical, Pin } from 'lucide-react'
import { Fragment, type MouseEvent, type ReactNode, useState } from 'react'

import type { MoreRows } from '@/api/pages'
import { Button, IconButton } from '@/components/button'
import { Menu, type MenuEntry, MenuItems } from '@/components/menu'
import { ErrorState, Skeleton } from '@/components/states'
import { ResizeHandle } from '@/components/table-columns'
import { cx } from '@/lib/cx'
import { plural } from '@/lib/format'
import { projectInAddress, useStored } from '@/lib/stored'

export interface GridColumn<Row> {
  id: string
  title: string
  /** What is calculated, as help for the title. */
  code?: string | undefined
  cell: (row: Row) => ReactNode
  /** Pixels, before anybody has changed it. */
  width?: number
  align?: 'right'
  /** Opens with a click on the title. */
  menu?: readonly MenuEntry[]
  order?: 'ascending' | 'descending' | undefined
}

interface DataGridProps<Row> {
  label: string
  /** Names the table in what this browser remembers. */
  name: string
  columns: readonly GridColumn<Row>[]
  /** Undefined while loading. */
  rows: readonly Row[] | undefined
  rowKey: (row: Row) => string
  error?: Error | null
  onRetry?: () => void
  /** The rows belong to the query before this one. */
  isOld?: boolean
  empty: ReactNode
  /** What a row shows below itself. */
  expand?: ((row: Row) => ReactNode) | undefined
  canExpand?: (row: Row) => boolean
  rowMenu?: (row: Row) => readonly MenuEntry[]
  /** Small buttons in front of the menu of the row. */
  rowActions?: (row: Row) => ReactNode
  isDanger?: (row: Row) => boolean
  /** A line of text above the row, such as its day, if it differs from that of the row before. */
  sectionOf?: ((row: Row) => string) | undefined
  selectedKey?: string | null
  /** Stay in sight at the left while the table is moved. */
  pinned?: readonly string[]
  /** In front of each row, such as a box to select it. */
  lead?: { header: ReactNode; cell: (row: Row) => ReactNode } | undefined
  more?: MoreRows | undefined
  /** What the rows are, for the count below. */
  noun?: string
  /** Several of them, if it is not only an `s` more. */
  nouns?: string
}

const WIDTH = 220
/** Of the parts in front of the columns. */
const NARROW = 36

const isWidths = (value: unknown): Record<string, number> | undefined =>
  typeof value === 'object' && value !== null && !Array.isArray(value)
    ? Object.fromEntries(Object.entries(value).filter((pair): pair is [string, number] => typeof pair[1] === 'number'))
    : undefined
const NO_WIDTHS: Record<string, number> = {}

/** Presses on these have a meaning of their own. */
const PRESSABLE = 'a, button, input, label, [role=button], [role=menu], [tabindex]:not([tabindex="-1"])'

/**
 * A table whose columns people choose: menus in the titles, rows that open, a menu for each row. For the usual lists,
 * `DataTable` is simpler.
 */
export function DataGrid<Row>({
  label,
  name,
  columns,
  rows,
  rowKey,
  error = null,
  onRetry,
  isOld = false,
  empty,
  expand,
  canExpand = () => true,
  rowMenu,
  rowActions,
  isDanger,
  sectionOf,
  selectedKey = null,
  pinned = [],
  lead,
  more,
  noun = 'row',
  nouns = `${noun}s`,
}: DataGridProps<Row>) {
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set())
  const [widths, setWidths] = useStored(`widths:${projectInAddress()}:${name}`, isWidths, NO_WIDTHS)
  if (error) return <ErrorState error={error} {...(onRetry && { onRetry })} />

  const widthOf = ({ id, width = WIDTH }: GridColumn<Row>) => widths[id] ?? width
  const ordered = [...columns.filter(({ id }) => pinned.includes(id)), ...columns.filter(({ id }) => !pinned.includes(id))]
  const start = (expand ? NARROW : 0) + (lead ? NARROW : 0)
  const hasEnd = rowMenu !== undefined || rowActions !== undefined
  const endWidth = (rowMenu ? 44 : 0) + (rowActions ? 44 : 0)
  // The columns in front of a pinned one say how far it stays from the edge.
  const lefts = new Map<string, number>()
  let left = start
  for (const column of ordered) {
    if (!pinned.includes(column.id)) break
    lefts.set(column.id, left)
    left += widthOf(column)
  }
  const total = start + endWidth + ordered.reduce((sum, column) => sum + widthOf(column), 0)
  const span = ordered.length + (expand ? 1 : 0) + (lead ? 1 : 0) + (hasEnd ? 1 : 0)
  const isPinning = lefts.size > 0
  const stick = (at: number) => ({ position: 'sticky' as const, left: at, zIndex: 1 })

  const toggle = (key: string) => {
    const next = new Set(open)
    if (!next.delete(key)) next.add(key)
    setOpen(next)
  }
  const press = (event: MouseEvent<HTMLTableRowElement>, row: Row) => {
    const target = event.target as Element
    // Popups are outside of the row on the page, but React passes their events on.
    if (!event.currentTarget.contains(target) || target.closest(PRESSABLE)) return
    // Someone marks text to copy it.
    if (window.getSelection()?.toString()) return
    toggle(rowKey(row))
  }
  const resize = (id: string, width: number | undefined) => {
    const { [id]: _before, ...rest } = widths
    setWidths(width === undefined ? rest : { ...rest, [id]: Math.round(width) })
  }

  let section: string | null = null
  return (
    <div className="rounded-lg border border-line bg-surface">
      {/* Positioned: hidden labels would otherwise widen the page. */}
      <div className="relative overflow-x-auto rounded-t-lg">
        <table
          aria-label={label}
          aria-busy={rows === undefined || isOld}
          style={{ minWidth: total }}
          className={cx('w-full table-fixed border-separate border-spacing-0', isOld && 'opacity-60')}
        >
          <thead>
            <tr className="text-left text-xs text-muted [&_th]:h-9 [&_th]:border-b [&_th]:border-line [&_th]:bg-surface [&_th]:font-medium">
              {lead && (
                <th scope="col" style={{ width: NARROW, ...(isPinning && stick(0)) }} className="pl-3">
                  {lead.header}
                </th>
              )}
              {expand && (
                <th scope="col" style={{ width: NARROW, ...(isPinning && stick(lead ? NARROW : 0)) }}>
                  <span className="sr-only">Details</span>
                </th>
              )}
              {ordered.map((column) => (
                <Title key={column.id} column={column} width={widthOf(column)} left={lefts.get(column.id)} onResize={(width) => resize(column.id, width)} />
              ))}
              {hasEnd && (
                <th scope="col" style={{ width: endWidth }}>
                  <span className="sr-only">Actions</span>
                </th>
              )}
            </tr>
          </thead>
          <tbody>
            {rows === undefined &&
              Array.from({ length: 8 }, (_, index) => (
                <tr key={index}>
                  <td colSpan={span} className="border-b border-line px-3 py-2">
                    <Skeleton />
                  </td>
                </tr>
              ))}
            {rows?.map((row) => {
              const key = rowKey(row)
              const isOpen = open.has(key)
              const opens = expand !== undefined && canExpand(row)
              const nextSection = sectionOf?.(row) ?? null
              const isNewSection = nextSection !== null && nextSection !== section
              section = nextSection
              const danger = isDanger?.(row) ?? false
              const back = danger ? 'bg-danger-soft' : key === selectedKey ? 'bg-accent-soft' : 'bg-surface group-hover/row:bg-sunken'
              return (
                <Fragment key={key}>
                  {isNewSection && (
                    <tr>
                      <td colSpan={span} className="border-b border-line bg-sunken px-3 py-1 text-xs font-medium text-muted">
                        {nextSection}
                      </td>
                    </tr>
                  )}
                  <tr
                    aria-selected={key === selectedKey || undefined}
                    {...(opens && { onClick: (event: MouseEvent<HTMLTableRowElement>) => press(event, row) })}
                    className={cx('group/row [&>td]:h-9 [&>td]:border-b [&>td]:border-line', opens && 'cursor-default')}
                  >
                    {lead && (
                      <td style={isPinning ? stick(0) : undefined} className={cx('pl-3', back)}>
                        {lead.cell(row)}
                      </td>
                    )}
                    {expand && (
                      <td style={isPinning ? stick(lead ? NARROW : 0) : undefined} className={cx('pl-1', back)}>
                        {opens && (
                          <IconButton
                            size="sm"
                            label={isOpen ? 'Show less' : 'Show more'}
                            aria-expanded={isOpen}
                            icon={isOpen ? <ChevronDown size={14} aria-hidden /> : <ChevronRight size={14} aria-hidden />}
                            onClick={() => toggle(key)}
                          />
                        )}
                      </td>
                    )}
                    {ordered.map((column) => {
                      const at = lefts.get(column.id)
                      return (
                        <td key={column.id} style={at === undefined ? undefined : stick(at)} className={cx('truncate px-3', back, column.align === 'right' && 'text-right tabular-nums')}>
                          {column.cell(row)}
                        </td>
                      )
                    })}
                    {hasEnd && (
                      <td className={cx('pr-2', back)}>
                        <span className="flex items-center justify-end gap-1">
                          {rowActions?.(row)}
                          {rowMenu && <RowMenu entries={() => rowMenu(row)} />}
                        </span>
                      </td>
                    )}
                  </tr>
                  {isOpen && opens && (
                    <tr>
                      <td colSpan={span} className="border-b border-line bg-page p-0">
                        {expand(row)}
                      </td>
                    </tr>
                  )}
                </Fragment>
              )
            })}
          </tbody>
        </table>
        {rows?.length === 0 && empty}
      </div>
      {rows && rows.length > 0 && more && <End more={more} count={rows.length} noun={noun} nouns={nouns} />}
    </div>
  )
}

interface TitleProps<Row> {
  column: GridColumn<Row>
  width: number
  left: number | undefined
  onResize: (width: number | undefined) => void
}

function Title<Row>({ column: { title, code, menu, order, align }, width, left, onResize }: TitleProps<Row>) {
  const Arrow = order === 'ascending' ? ArrowUp : ArrowDown
  const content = (
    <>
      <span className="truncate">{title}</span>
      {left !== undefined && <Pin size={12} aria-label="Pinned" className="shrink-0" />}
      {order && <Arrow size={12} aria-hidden className="shrink-0" />}
    </>
  )
  return (
    <th
      scope="col"
      aria-sort={order ?? (menu ? 'none' : undefined)}
      title={code}
      style={{ width, ...(left !== undefined && { position: 'sticky', left, zIndex: 2 }) }}
      className={cx('relative px-3', align === 'right' && 'text-right', left !== undefined && 'border-r')}
    >
      {menu ? (
        <Menu
          trigger={
            <button type="button" className={cx('-mx-1.5 inline-flex h-7 max-w-full items-center gap-1 rounded-sm px-1.5 hover:bg-sunken data-popup-open:bg-sunken', order && 'text-text')}>
              {content}
              <ChevronDown size={12} aria-hidden className="shrink-0" />
            </button>
          }
        >
          <div className="max-w-72 px-2 py-1.5">
            <div className="font-medium wrap-anywhere">{title}</div>
            {code !== undefined && code !== title && <div className="font-mono text-xs text-muted wrap-anywhere">{code}</div>}
          </div>
          <MenuItems items={menu} />
        </Menu>
      ) : (
        <span className="inline-flex max-w-full items-center gap-1">{content}</span>
      )}
      <ResizeHandle onResize={onResize} />
    </th>
  )
}

/** The entries are made when the menu opens: a page has hundreds of rows. */
function RowMenu({ entries }: { entries: () => readonly MenuEntry[] }) {
  return (
    <Menu align="end" trigger={<IconButton size="sm" label="More" icon={<EllipsisVertical size={14} aria-hidden />} />}>
      <Entries of={entries} />
    </Menu>
  )
}
const Entries = ({ of }: { of: () => readonly MenuEntry[] }) => <MenuItems items={of()} />

function End({ more, count, noun, nouns }: { more: MoreRows; count: number; noun: string; nouns: string }) {
  return (
    <div className="flex min-h-10 flex-wrap items-center gap-3 border-t border-line px-3 py-1.5 text-xs text-muted">
      {more.hasMore ? (
        <>
          <span>Showing the first {plural(count, noun, nouns)}</span>
          <Button size="sm" loading={more.isLoading} onClick={more.load}>
            Load more
          </Button>
        </>
      ) : (
        <span>{count === 1 ? `1 ${noun}` : `All ${plural(count, noun, nouns)}`}</span>
      )}
      {more.error && <span role="alert" className="text-danger">{more.error.message}</span>}
    </div>
  )
}
