import { ChevronDown, Copy, Download, ExternalLink, Info, Maximize2 } from 'lucide-react'
import type { ReactNode } from 'react'

import { Button, IconButton } from '@/components/button'
import { AppLink } from '@/components/app-link'
import { ErrorBoundary } from '@/components/error-boundary'
import { Menu, MenuChoice, MenuItem, MenuSeparator } from '@/components/menu'
import { Popover } from '@/components/popover'
import { Select } from '@/components/select'
import { toast } from '@/components/toast'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'

import { csvOf, jsonOf, saveTile, type TileTable } from './exports'

interface WebTileProps {
  title: string
  /** Opens at the "i" behind the title. */
  about?: ReactNode
  /** At the right of the title: tabs, table or graph. */
  tabs?: ReactNode
  /** Below the box: copy, insight, more. */
  buttons?: ReactNode
  children: ReactNode
  className?: string
}

/** A titled box with its tabs above it and its buttons below it. A fault in one leaves the others alone. */
export function WebTile({ title, about, tabs, buttons, children, className }: WebTileProps) {
  return (
    <section aria-label={title} className={cx('@container flex min-w-0 flex-col', className)}>
      <div className="mb-2 flex flex-wrap items-center gap-2">
        <div className="ml-1 flex min-w-0 flex-1 items-center gap-1">
          <h2 className="text-lg font-semibold whitespace-nowrap">{title}</h2>
          {about && <About title={title}>{about}</About>}
        </div>
        {tabs}
      </div>
      <div className="flex min-w-0 flex-1 flex-col rounded-md border border-line bg-surface">
        <ErrorBoundary>{children}</ErrorBoundary>
      </div>
      {buttons && <div className="my-2 flex flex-wrap justify-end gap-2 empty:hidden">{buttons}</div>}
    </section>
  )
}

function About({ title, children }: { title: string; children: ReactNode }) {
  return (
    <Popover label={`About ${title}`} trigger={<IconButton size="sm" variant="ghost" label={`About ${title}`} icon={<Info size={14} aria-hidden />} />}>
      <div className="max-w-96 p-3">
        <h3 className="mb-1 font-semibold">{title}</h3>
        <div className="text-muted">{children}</div>
      </div>
    </Popover>
  )
}

export interface TabChoice {
  id: string
  tab: string
}

interface TileTabsProps {
  /** Says what is chosen, for screen readers. */
  label: string
  options: readonly TabChoice[]
  value: string
  onChange: (id: string) => void
  /** Where each menu begins. What is before the first one is a button of its own. */
  splits?: readonly number[]
}

const SEGMENT = 'h-7 border border-l-0 border-control px-2 text-xs font-medium whitespace-nowrap first:rounded-l-md first:border-l last:rounded-r-md outline-offset-[-2px]'
const segment = (isOn: boolean) => cx(SEGMENT, isOn ? 'bg-solid text-on-solid' : 'bg-surface hover:bg-sunken')

/** Buttons side by side, with the rarer ones in menus. In a narrow tile one list with all. */
export function TileTabs({ label, options, value, onChange, splits = [] }: TileTabsProps) {
  const buttons = options.slice(0, splits[0] ?? options.length)
  const menus = splits.map((start, index) => options.slice(start, splits[index + 1]))
  return (
    <>
      <div role="group" aria-label={label} className="hidden @min-[30rem]:flex">
        {buttons.map(({ id, tab }) => (
          <button key={id} type="button" aria-pressed={id === value} onClick={() => onChange(id)} className={segment(id === value)}>
            {tab}
          </button>
        ))}
        {menus.map((group) => {
          const [first] = group
          if (!first) return null
          const chosen = group.find(({ id }) => id === value)
          return (
            <Menu
              key={first.id}
              align="end"
              trigger={
                <button type="button" className={cx(segment(chosen !== undefined), 'inline-flex items-center gap-1')}>
                  {(chosen ?? first).tab}
                  <ChevronDown size={12} aria-hidden />
                </button>
              }
            >
              <MenuChoice label={label} value={value} onChange={onChange} options={group.map(({ id, tab }) => ({ value: id, label: tab }))} />
            </Menu>
          )
        })}
      </div>
      <div className="@min-[30rem]:hidden">
        <Select inline aria-label={label} options={options.map(({ id, tab }) => ({ value: id, label: tab }))} value={value} onChange={onChange} />
      </div>
    </>
  )
}

/** Copies what the tile shows, with its raw numbers, or saves it. */
export function CopyTable({ title, table }: { title: string; table: TileTable | null }) {
  if (!table || table.rows.length === 0) return null
  const copy = (text: string) =>
    void copyText(text).then(
      () => toast.success('Copied', title),
      (error: unknown) => toast.error('Could not copy', error instanceof Error ? error.message : undefined),
    )
  // A spreadsheet puts text with tabs into its cells.
  const sheet = () => [table.columns, ...table.rows].map((row) => row.map((value) => String(value ?? '').replace(/[\t\r\n]+/g, ' ')).join('\t')).join('\n')
  return (
    <Menu align="end" trigger={<Button size="sm" icon={<Copy size={14} aria-hidden />}>Copy</Button>}>
      <MenuItem onSelect={() => copy(csvOf(table))}>CSV</MenuItem>
      <MenuItem onSelect={() => copy(jsonOf(table))}>JSON</MenuItem>
      <MenuItem onSelect={() => copy(sheet())}>Excel</MenuItem>
      <MenuSeparator />
      <MenuItem icon={<Download size={14} aria-hidden />} onSelect={() => saveTile(title, table)}>
        Download as CSV
      </MenuItem>
    </Menu>
  )
}

/** Looks like a small button, and opens in a new tab like any link. */
export function InsightLink({ href }: { href: string }) {
  return (
    <AppLink
      href={href}
      className="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md border border-control bg-surface px-2 text-xs font-medium whitespace-nowrap hover:bg-sunken"
    >
      <ExternalLink size={14} aria-hidden />
      Open as new insight
    </AppLink>
  )
}

export function MoreButton({ title, onClick }: { title: string; onClick: () => void }) {
  return (
    <Button size="sm" icon={<Maximize2 size={14} aria-hidden />} aria-label={`Show more: ${title}`} onClick={onClick}>
      Show more
    </Button>
  )
}
