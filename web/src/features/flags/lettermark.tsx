/** A, B, C … for variants, and a number for condition sets. */
export function Mark({ children }: { children: string | number }) {
  return (
    <span aria-hidden className="inline-flex size-5 shrink-0 items-center justify-center rounded-sm bg-sunken text-xs font-semibold text-muted">
      {children}
    </span>
  )
}

export const letterOf = (index: number): string => String.fromCharCode(65 + (index % 26))
