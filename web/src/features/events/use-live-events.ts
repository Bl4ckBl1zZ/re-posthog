import { useEffect, useReducer, useState } from 'react'

import type { ApiError } from '@/api/request'
import { followStream, type StreamStatus } from '@/api/event-stream'

import { type LiveEvent, liveEventsPath, parseLiveEvent } from './api'

/** Older events drop out, so the page can stay open all day. */
export const MAX_EVENTS = 1000
/** Busy projects send hundreds a second. The table changes at most this often. */
const FLUSH_MS = 250

interface State {
  events: LiveEvent[]
  total: number
  status: StreamStatus
  error: ApiError | null
}

type Action =
  | { type: 'reset' }
  | { type: 'add'; events: LiveEvent[] }
  | { type: 'status'; status: StreamStatus; error: ApiError | null }

const EMPTY: State = { events: [], total: 0, status: 'connecting', error: null }

function reduce(state: State, action: Action): State {
  switch (action.type) {
    case 'reset':
      return { ...EMPTY, status: state.status, error: state.error }
    case 'add': {
      // After a reconnect the server sends some events a second time.
      const seen = new Set(state.events.map(({ uuid }) => uuid))
      const fresh = action.events.filter(({ uuid }) => !seen.has(uuid) && seen.add(uuid))
      if (fresh.length === 0) return state
      return {
        ...state,
        total: state.total + fresh.length,
        events: [...fresh.toReversed(), ...state.events].slice(0, MAX_EVENTS),
      }
    }
    case 'status':
      return { ...state, status: action.status, error: action.error }
  }
}

/** Newest first. While paused it stays connected to nothing and keeps what is on screen. */
export function useLiveEvents(teamId: number, filter: { event: string; person: string; properties: string }, paused: boolean) {
  const [state, dispatch] = useReducer(reduce, EMPTY)
  const [attempt, setAttempt] = useState(0)
  const { event, person, properties } = filter

  useEffect(() => dispatch({ type: 'reset' }), [teamId, event, person, properties])

  useEffect(() => {
    if (paused) return
    const controller = new AbortController()
    let waiting: LiveEvent[] = []
    const flush = setInterval(() => {
      if (waiting.length === 0) return
      dispatch({ type: 'add', events: waiting })
      waiting = []
    }, FLUSH_MS)
    void followStream(
      liveEventsPath(teamId),
      { query: { event, distinct_id: person, properties }, signal: controller.signal },
      {
        onMessage: (data) => {
          const next = parseLiveEvent(data)
          if (next) waiting.push(next)
        },
        onStatus: (status, error) => dispatch({ type: 'status', status, error: error ?? null }),
      },
    )
    return () => {
      controller.abort()
      clearInterval(flush)
    }
  }, [teamId, event, person, properties, paused, attempt])

  return { ...state, clear: () => dispatch({ type: 'reset' }), retry: () => setAttempt(attempt + 1) }
}
