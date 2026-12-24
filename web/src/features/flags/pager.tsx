import { ChevronLeft, ChevronRight } from 'lucide-react'

import { IconButton } from '@/components/button'
import { formatNumber } from '@/lib/format'

interface PagerProps {
  /** From 1 on. */
  page: number
  size: number
  count: number
  onChange: (page: number) => void
  /** One and many: `['flag', 'flags']`. */
  noun: readonly [string, string]
}

const textOf = ({ page, size, count, noun }: Omit<PagerProps, 'onChange'>) => {
  const first = (page - 1) * size + 1
  const last = Math.min(page * size, count)
  const shown = first === last ? formatNumber(last) : `${formatNumber(first)}-${formatNumber(last)}`
  return `${shown} of ${formatNumber(count)} ${noun[count === 1 ? 0 : 1]}`
}

/** "1-100 of 240 flags", for above a list. */
export function PageCount(props: Omit<PagerProps, 'onChange'>) {
  if (props.count === 0 || (props.page - 1) * props.size >= props.count) return null
  return (
    <span role="status" className="text-muted">
      {textOf(props)}
    </span>
  )
}

/** Goes through the pages of a list. Nothing while there is only one. */
export function Pager({ page, size, count, onChange, noun }: PagerProps) {
  const last = Math.max(1, Math.ceil(count / size))
  if (last === 1 && page === 1) return null
  return (
    <nav aria-label="Pages" className="flex items-center justify-end gap-2 border-t border-line px-4 py-2 text-muted">
      <span>{textOf({ page: Math.min(page, last), size, count, noun })}</span>
      <IconButton size="sm" label="Previous page" icon={<ChevronLeft size={14} aria-hidden />} disabled={page <= 1} onClick={() => onChange(Math.min(page - 1, last))} />
      <IconButton size="sm" label="Next page" icon={<ChevronRight size={14} aria-hidden />} disabled={page >= last} onClick={() => onChange(page + 1)} />
    </nav>
  )
}
