import type { ReactNode } from 'react'

interface AuthLayoutProps {
  title: string
  description?: ReactNode
  children: ReactNode
  /** Other ways to go on, below the form. */
  footer?: ReactNode
}

/** A single task in the middle of the screen, without the navigation. */
export function AuthLayout({ title, description, children, footer }: AuthLayoutProps) {
  return (
    <main className="flex min-h-dvh flex-col items-center px-4 py-10 sm:justify-center">
      <title>{`${title} · Analytics`}</title>
      <div className="w-full max-w-sm">
        <div className="mb-5 flex items-center gap-2 font-semibold">
          <img src="/icon.svg" alt="" className="size-7" />
          Analytics
        </div>
        <div className="rounded-lg border border-line bg-surface p-5">
          <h1 className="text-lg font-semibold">{title}</h1>
          {description && <p className="mt-1 text-muted">{description}</p>}
          <div className="mt-4">{children}</div>
        </div>
        {footer && <div className="mt-4 text-center text-muted">{footer}</div>}
      </div>
    </main>
  )
}

/** Look of a link inside text. */
export const TEXT_LINK = 'font-medium text-accent underline underline-offset-2 hover:no-underline'
