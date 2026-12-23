import { useEffect, useState } from 'react'

import { type Log, type LogsFilter, newLogs } from './api'

const PAUSE_MS = 2000
/** Older ones drop out, so that the page can stay open all day. */
export const MAX_LIVE = 1000

/** Logs as they arrive, the latest first, while `on`. Starts again when the filter changes. */
export function useLiveLogs(teamId: number, filter: LogsFilter, on: boolean) {
  const [state, setState] = useState<{ logs: Log[]; error: Error | null }>({ logs: [], error: null })
  const key = JSON.stringify(filter)
  useEffect(() => {
    if (!on) return
    const stop = new AbortController()
    const wanted = JSON.parse(key) as LogsFilter
    let checkpoint = new Date(Date.now() - 60_000).toISOString()
    let timer: ReturnType<typeof setTimeout>
    setState({ logs: [], error: null })
    const next = async () => {
      try {
        const { results } = await newLogs(teamId, wanted, checkpoint, stop.signal)
        if (stop.signal.aborted) return
        checkpoint = results[0]?.live_logs_checkpoint ?? checkpoint
        setState(({ logs }) => {
          // Those near the checkpoint come again.
          const seen = new Set(logs.map(({ uuid }) => uuid))
          const fresh = results.filter(({ uuid }) => !seen.has(uuid))
          if (fresh.length === 0) return { logs, error: null }
          const all = [...fresh, ...logs].sort((a, b) => (a.timestamp < b.timestamp ? 1 : -1))
          return { logs: all.slice(0, MAX_LIVE), error: null }
        })
      } catch (error) {
        if (stop.signal.aborted) return
        setState(({ logs }) => ({ logs, error: error as Error }))
      }
      timer = setTimeout(() => void next(), PAUSE_MS)
    }
    void next()
    return () => {
      stop.abort()
      clearTimeout(timer)
    }
  }, [teamId, key, on])
  return state
}
