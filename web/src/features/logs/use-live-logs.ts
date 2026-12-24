import { useEffect, useState } from 'react'

import { type Log, type LogsFilter, newLogs } from './api'

const FASTEST_MS = 1000
const SLOWEST_MS = 5000
/** Older ones drop out, so that the page can stay open all day. */
export const MAX_LIVE = 1000

interface Live {
  /** What has come since the list was loaded, the latest first. */
  logs: Log[]
  /** Those of the last answer, which are marked for a moment. */
  fresh: ReadonlySet<string>
  error: Error | null
}
const NOTHING: Live = { logs: [], fresh: new Set(), error: null }

/**
 * Logs as they arrive, while `on`. What has come stays when it is switched off, until `key` changes: that is
 * the filter and the time of the last refresh. Waits while nobody looks at the page.
 */
export function useLiveLogs(teamId: number, filter: LogsFilter, on: boolean, key: string): Live {
  const [state, setState] = useState<Live & { key: string }>({ ...NOTHING, key })
  const wanted = JSON.stringify(filter)
  useEffect(() => {
    if (!on) return
    const stop = new AbortController()
    const asked = JSON.parse(wanted) as LogsFilter
    let checkpoint = new Date(Date.now() - 10_000).toISOString()
    let pause = FASTEST_MS
    let timer: ReturnType<typeof setTimeout>
    const next = async () => {
      if (!document.hidden) {
        try {
          const { results } = await newLogs(teamId, asked, checkpoint, stop.signal)
          if (stop.signal.aborted) return
          checkpoint = results[0]?.live_logs_checkpoint ?? checkpoint
          pause = results.length > 0 ? FASTEST_MS : Math.min(SLOWEST_MS, pause * 1.5)
          setState((before) => {
            const logs = before.key === key ? before.logs : []
            // Those near the checkpoint come again.
            const seen = new Set(logs.map(({ uuid }) => uuid))
            const added = results.filter(({ uuid }) => !seen.has(uuid))
            if (added.length === 0) return { key, logs, fresh: before.fresh, error: null }
            const all = [...added, ...logs].sort((a, b) => (a.timestamp < b.timestamp ? 1 : -1))
            return { key, logs: all.slice(0, MAX_LIVE), fresh: new Set(added.map(({ uuid }) => uuid)), error: null }
          })
        } catch (error) {
          if (stop.signal.aborted) return
          pause = SLOWEST_MS
          setState((before) => ({ ...(before.key === key ? before : { ...NOTHING, key }), error: error as Error }))
        }
      }
      timer = setTimeout(() => void next(), pause)
    }
    void next()
    return () => {
      stop.abort()
      clearTimeout(timer)
    }
  }, [teamId, wanted, on, key])
  return state.key === key ? { ...state, error: on ? state.error : null } : NOTHING
}
