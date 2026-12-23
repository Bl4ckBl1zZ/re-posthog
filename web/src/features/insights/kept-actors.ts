import { useNavigate, useRouterState } from '@tanstack/react-router'
import { useCallback } from 'react'

import type { Actors } from './actors'

declare module '@tanstack/react-router' {
  interface HistoryState {
    /** The open list of people behind a number, and what the number belongs to. */
    people?: { of: string; actors: Actors } | undefined
  }
}

/**
 * The people behind a number that somebody has opened. They belong to the entry in the history of the
 * browser, so that Back from a person shows the list again. The address would be too long for them.
 */
export function useKeptActors(of: string): [Actors | null, (actors: Actors | null) => void] {
  const navigate = useNavigate()
  const actors = useRouterState({
    select: ({ location }) => (location.state.people?.of === of ? location.state.people.actors : null),
  })
  const setActors = useCallback(
    (next: Actors | null) =>
      void navigate({
        to: '.',
        search: true,
        hash: true,
        state: (before) => ({ ...before, people: next ? { of, actors: next } : undefined }),
        replace: true,
        resetScroll: false,
        ignoreBlocker: true,
      }),
    [navigate, of],
  )
  return [actors, setActors]
}
