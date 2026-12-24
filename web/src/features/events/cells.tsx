import { ListFilter } from 'lucide-react'
import type { ReactNode } from 'react'

import { IconButton } from '@/components/button'
import { CopyButton } from '@/components/code-block'
import type { PropertyFilter } from '@/components/property-filter'
import { TimeAgo } from '@/components/time'
import { WithIcon } from '@/components/value-icon'
import { formatDateTime } from '@/lib/format'
import { eventLabel } from '@/lib/labels'

import { codeOf, propertyIn, toText } from './explore'

const isAddress = (text: string) => /^https?:\/\/\S+$/i.test(text) && URL.canParse(text)
/** ClickHouse and the server write times in this way. */
const isTimeText = (text: string) => /^\d{4}-\d\d-\d\d[T ]\d\d:\d\d:\d\d/.test(text) && !Number.isNaN(Date.parse(text))

/** A time as people have chosen to see times in tables. */
export function TimeCell({ value, zone, isAbsolute }: { value: unknown; zone: string; isAbsolute: boolean }) {
  const text = toText(value)
  if (!isTimeText(text)) return <span className="text-muted">–</span>
  return isAbsolute ? <time dateTime={text} className="tabular-nums">{formatDateTime(text, zone)}</time> : <TimeAgo value={text} />
}

/** Any value of a column that has no look of its own. With its property, some have a picture. */
export function ValueCell({ value, property }: { value: unknown; property?: string | undefined }) {
  const text = toText(value)
  if (text === '') return <span className="text-muted">–</span>
  if (isAddress(text)) {
    return (
      <a href={text} target="_blank" rel="noreferrer noopener" title={text} className="hover:text-accent hover:underline">
        {text}
      </a>
    )
  }
  return (
    <span title={text}>
      <WithIcon property={property} value={text}>
        {text}
      </WithIcon>
    </span>
  )
}

/** An id that is long, with a button to copy it. */
export function IdCell({ id, children }: { id: string; children?: ReactNode }) {
  if (id === '') return <span className="text-muted">–</span>
  return (
    <span className="flex min-w-0 items-center gap-1">
      <span title={id} className="min-w-0 truncate font-mono text-xs">
        {children ?? id}
      </span>
      <CopyButton text={id} label="Copy ID" />
    </span>
  )
}

/** The name that people know, with the stored one as help. */
export function EventName({ name, element }: { name: string; element?: string | undefined }) {
  return (
    <span title={name} className="font-medium">
      {element ?? eventLabel(name)}
    </span>
  )
}

/** The condition that a value of this column stands for, if there is one. */
export function filterOfCell(column: string, value: unknown): PropertyFilter | null {
  const property = propertyIn(codeOf(column))
  if (!property || !['string', 'number', 'boolean'].includes(typeof value) || value === '') return null
  return { type: property.kind, key: property.key, operator: 'exact', value: [value as string | number | boolean] }
}

/** A value with a button to see only rows with it, which comes with the mouse or the keyboard. */
export function Filterable({ onFilter, children }: { onFilter: () => void; children: ReactNode }) {
  return (
    <span className="group/cell flex min-w-0 items-center gap-1">
      <span className="min-w-0 truncate">{children}</span>
      <span className="shrink-0 opacity-0 group-hover/cell:opacity-100 focus-within:opacity-100 pointer-coarse:opacity-100">
        <IconButton size="sm" label="Filter by this value" icon={<ListFilter size={12} aria-hidden />} onClick={onFilter} />
      </span>
    </span>
  )
}
