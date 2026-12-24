import { useInfiniteQuery } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { MonitorPlay, Play, X } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'

import { useCurrentProject } from '@/app/session'
import { BackLink } from '@/components/back-link'
import { Button, IconButton } from '@/components/button'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Panel } from '@/components/page'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'

import { listRecordings } from './api'
import { kioskFilters } from './kiosk'
import { RecordingView } from './recording-view'
import type { KioskSearch } from './routes'
import { MEMORY } from './tabs'

const route = getRouteApi('/signed-in/project/$teamId/replay/kiosk')

const RANGES = [
  { value: '-1h', label: 'Last hour' },
  { value: '-24h', label: 'Last 24 hours' },
  { value: '-7d', label: 'Last 7 days' },
  { value: '-30d', label: 'Last 30 days' },
  { value: '-90d', label: 'Last 90 days' },
]
const USUAL_RANGE = '-30d'

/** Plays recordings one after the other, for a screen on the wall. */
export function KioskPage() {
  const search = route.useSearch()
  const navigate = route.useNavigate()
  if (search.on) {
    const stop = () => {
      if (document.fullscreenElement) void document.exitFullscreen()
      void navigate({ search: { ...search, on: undefined }, replace: true })
    }
    return <Kiosk search={search} onStop={stop} />
  }
  return (
    <>
      <SceneHeader
        name="Kiosk mode"
        icon={<MonitorPlay size={18} />}
        back={
          <BackLink to="/project/$teamId/replay" memoryKey={MEMORY}>
            Session replay
          </BackLink>
        }
      />
      <div className="mx-auto max-w-md pt-6">
        <Setup
          search={search}
          onStart={(chosen) => {
            // Only a click may ask for it.
            void document.documentElement.requestFullscreen().catch(() => undefined)
            void navigate({ search: { ...chosen, on: true }, replace: true })
          }}
        />
      </div>
    </>
  )
}

function Setup({ search, onStart }: { search: KioskSearch; onStart: (chosen: KioskSearch) => void }) {
  const [page, setPage] = useState(search.page ?? '')
  const [from, setFrom] = useState(search.from ?? USUAL_RANGE)
  const [min, setMin] = useState(String(search.min ?? 5))
  const [flag, setFlag] = useState(search.flag ?? '')
  const [variant, setVariant] = useState(search.variant ?? '')
  const isUnfinished = flag.trim() !== '' && variant.trim() === ''
  return (
    <Panel title="Kiosk mode" description="Plays recordings on a loop. The filters say which.">
      <Form
        onSubmit={() =>
          onStart({
            page: page.trim() || undefined,
            from,
            min: Math.max(0, Number(min) || 0),
            flag: flag.trim() || undefined,
            variant: flag.trim() === '' ? undefined : variant.trim() || undefined,
          })
        }
      >
        <TextField label="Pages visited (contains)" placeholder="Such as /welcome. Empty for all" autoFocus value={page} onValueChange={setPage} />
        <Field label="Date range">
          <Select options={RANGES} value={from} onChange={setFrom} />
        </Field>
        <TextField label="Minimum active duration (seconds)" type="number" min={0} step={1} value={min} onValueChange={setMin} />
        <TextField label="Feature flag (optional)" placeholder="Key of the flag, such as new-checkout" autoComplete="off" value={flag} onValueChange={setFlag} />
        <TextField
          label="Feature flag value"
          placeholder="Such as true, control or variant-a"
          autoComplete="off"
          value={variant}
          onValueChange={setVariant}
          disabled={flag.trim() === ''}
        />
        <Button type="submit" variant="primary" icon={<Play size={14} aria-hidden />} disabledReason={isUnfinished ? 'Enter a value of the feature flag' : undefined}>
          Start kiosk
        </Button>
      </Form>
    </Panel>
  )
}

/** So many until it starts again. */
const ROUND = 50

function Kiosk({ search, onStop }: { search: KioskSearch; onStop: () => void }) {
  const { team } = useCurrentProject()
  const filters = useMemo(() => kioskFilters(search), [search])
  const list = useInfiniteQuery({
    queryKey: ['recordings', team.id, 'kiosk', filters, team.timezone],
    queryFn: ({ pageParam, signal }) => listRecordings(team.id, { filters, limit: ROUND }, team.timezone, pageParam, signal),
    initialPageParam: null as string | null,
    getNextPageParam: () => null,
    // The list must not change in the middle of a round.
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  })
  const rows = list.data?.pages[0]?.results
  const [{ round, index }, setPlace] = useState({ round: 0, index: 0 })
  const current = rows?.[index] ?? rows?.[0]
  const { refetch } = list
  const next = () => {
    if (rows !== undefined && index + 1 < rows.length) return setPlace({ round, index: index + 1 })
    // New ones come in between two rounds. Without an answer the old ones start again.
    void refetch().finally(() => setPlace({ round: round + 1, index: 0 }))
  }

  const stop = useRef(onStop)
  useEffect(() => {
    stop.current = onStop
  })
  useEffect(() => {
    let wasFull = document.fullscreenElement !== null
    // In full screen the browser takes Escape for itself, and only says that it is over.
    const onChange = () => {
      const isFull = document.fullscreenElement !== null
      if (wasFull && !isFull) stop.current()
      wasFull = isFull
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') stop.current()
    }
    document.addEventListener('fullscreenchange', onChange)
    window.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('fullscreenchange', onChange)
      window.removeEventListener('keydown', onKey)
    }
  }, [])

  return createPortal(
    <section aria-label="Kiosk" className="fixed inset-0 z-30 flex flex-col bg-page">
      <div className="absolute top-2 right-2 z-10 opacity-40 focus-within:opacity-100 hover:opacity-100">
        <IconButton label="Leave kiosk mode (Esc)" variant="secondary" icon={<X size={16} aria-hidden />} onClick={onStop} />
      </div>
      {current ? (
        <RecordingView key={`${round} ${index} ${current.id}`} bare recordingId={current.id} onNext={next} />
      ) : list.isError ? (
        <ErrorState isPage error={list.error} onRetry={() => void list.refetch()} />
      ) : rows ? (
        <EmptyState isPage title="No recording fits" action={<Button onClick={onStop}>Change the filters</Button>} />
      ) : (
        <LoadingState label="Loading recordings…" />
      )}
    </section>,
    document.body,
  )
}
