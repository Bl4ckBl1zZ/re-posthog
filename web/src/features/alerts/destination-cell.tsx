import { ChevronDown, Copy } from 'lucide-react'

import { Menu, MenuItem } from '@/components/menu'
import { toast } from '@/components/toast'
import { copyText } from '@/lib/clipboard'

const copy = (text: string) =>
  void copyText(text).then(
    () => toast.success('Copied to the clipboard'),
    () => toast.error('This could not be copied'),
  )

/** The first address with the others behind a number. A click copies one. */
export function DestinationCell({ type, value }: { type: string; value: string }) {
  const parts = type === 'email' ? value.split(',').filter(Boolean) : [value]
  const [first, ...others] = parts
  if (first === undefined || first === '') return <span className="text-muted">–</span>
  if (type !== 'email') return <span className="wrap-anywhere text-muted">{first}</span>
  return (
    <span className="inline-flex max-w-full flex-wrap items-center gap-1 text-muted">
      <button type="button" title="Copy" onClick={() => copy(first)} className="group inline-flex min-w-0 items-center gap-1 rounded-sm hover:text-text">
        <span className="truncate">{first}</span>
        <Copy size={12} aria-hidden className="shrink-0 opacity-0 group-hover:opacity-100 group-focus-visible:opacity-100" />
      </button>
      {others.length > 0 && (
        <Menu
          trigger={
            <button
              type="button"
              aria-label={`${others.length} more recipients`}
              className="inline-flex h-5 items-center gap-0.5 rounded-sm bg-accent-soft px-1.5 text-xs font-medium text-accent"
            >
              +{others.length}
              <ChevronDown size={12} aria-hidden />
            </button>
          }
        >
          {others.map((address) => (
            <MenuItem key={address} icon={<Copy size={14} aria-hidden />} onSelect={() => copy(address)}>
              {address}
            </MenuItem>
          ))}
        </Menu>
      )}
    </span>
  )
}
