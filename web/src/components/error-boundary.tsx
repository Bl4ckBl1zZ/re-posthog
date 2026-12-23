import { useQueryErrorResetBoundary } from '@tanstack/react-query'
import { isNotFound, isRedirect } from '@tanstack/react-router'
import { Component, type ReactNode } from 'react'

import { ErrorState } from './states'

/** A new release removes old files, so a missing part of the app needs a reload. */
export const isOldBuild = (error: Error) => /dynamically imported module|module script/i.test(error.message)

interface CatchProps {
  children: ReactNode
  onReset: () => void
  retryOnChange: boolean
}

class Catch extends Component<CatchProps, { error: unknown }> {
  override state = { error: undefined as unknown }
  static getDerivedStateFromError(error: unknown) {
    return { error }
  }
  override componentDidUpdate(before: CatchProps) {
    const isNew = before.children !== this.props.children
    if (isNew && this.props.retryOnChange && this.state.error !== undefined) this.setState({ error: undefined })
  }
  override render() {
    const { error } = this.state
    if (error === undefined) return this.props.children
    // These are for the router.
    if (isNotFound(error) || isRedirect(error)) throw error
    const old = error instanceof Error && isOldBuild(error)
    return (
      <ErrorState
        title="This part does not work"
        error={new Error(old ? 'The app was updated in the meantime.' : 'The rest of the page still does.')}
        onRetry={() => {
          if (old) window.location.reload()
          this.props.onReset()
          this.setState({ error: undefined })
        }}
      />
    )
  }
}

/**
 * Keeps a fault in one part of a page from taking the others with it. Every `Panel` has one.
 * Give it a `key` that changes with its content, or an old fault stays. With `retryOnChange` every new
 * content is tried, for places that are not drawn often.
 */
export function ErrorBoundary({ children, retryOnChange = false }: { children: ReactNode; retryOnChange?: boolean }) {
  const { reset } = useQueryErrorResetBoundary()
  return <Catch onReset={reset} retryOnChange={retryOnChange}>{children}</Catch>
}
