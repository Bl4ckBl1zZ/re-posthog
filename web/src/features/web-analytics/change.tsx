import { ArrowDown, ArrowUp } from 'lucide-react'

import { cx } from '@/lib/cx'
import { formatNumber } from '@/lib/format'

/** How much a number changed, green when that is good. */
export function Change({ now, before, moreIsBad = false }: { now: number | null; before: number | null; moreIsBad?: boolean }) {
  if (now === null || before === null || before === 0) return null
  const percent = Math.round((100 * (now - before)) / before)
  const Arrow = percent < 0 ? ArrowDown : ArrowUp
  const tone = percent === 0 ? 'text-muted' : percent > 0 === moreIsBad ? 'text-danger' : 'text-success'
  return (
    <span className={cx('inline-flex items-center gap-0.5 text-xs whitespace-nowrap tabular-nums', tone)}>
      {percent !== 0 && <Arrow size={11} aria-hidden />}
      <span className="sr-only">{percent === 0 ? 'no change' : percent > 0 ? 'up' : 'down'}</span>
      {formatNumber(Math.abs(percent))}%
    </span>
  )
}
