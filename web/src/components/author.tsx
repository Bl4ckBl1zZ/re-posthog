import { initials } from '@/lib/initials'

type Maker = { first_name?: string; name?: string; email?: string }

/** Who made something, as in every list: a circle with the first letters, and the name. */
export function Author({ of }: { of: Maker | string | null | undefined }) {
  const name = typeof of === 'string' ? of : of?.first_name || of?.name || of?.email
  if (!name) return <span className="text-muted">–</span>
  return (
    <span className="flex min-w-0 items-center gap-1.5">
      <span aria-hidden className="inline-flex size-6 shrink-0 items-center justify-center rounded-full bg-accent-soft text-xs font-medium text-accent select-none">
        {initials(name)}
      </span>
      <span className="min-w-0 truncate" title={name}>
        {name}
      </span>
    </span>
  )
}
