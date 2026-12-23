import { useQuery } from '@tanstack/react-query'
import { useParams } from '@tanstack/react-router'
import { Lock } from 'lucide-react'
import { lazy, Suspense, useEffect, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { ApiError } from '@/api/request'
import { Button } from '@/components/button'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { TimeAgo } from '@/components/time'
import { type BreakdownColor, DashboardColors } from '@/features/insights/breakdown-colors'
import { LossMark } from '@/features/insights/loss'
import { ColorThemes, WithTheme } from '@/features/insights/themes'

import { type SharedObject, sharedQuery, sharedTileQuery, type TileInsight, unlock } from './api'
import { GroupedGrid } from './grouped-grid'
import { bandsOf, showsTabs } from './groups'
import { insightName } from './names'
import { TileResult } from './insight-tile'
import { heightOf, placeTiles } from './layout'
import { PlainTile } from './plain-tile'
import { TileFrame, useWasSeen } from './tile'

const SharedRecording = lazy(() =>
  import('@/features/replay/shared-recording').then((module) => ({ default: module.SharedRecording })),
)

/**
 * What a link shows to people without an account. It only talks to `/api/shared/`, or for a
 * recording to `/api/shared_recordings/`, which decide what they get. There are no links into the app.
 */
export function SharedPage() {
  return <Shared embedded={false} />
}

/** The same inside the page of somebody else. */
export function EmbeddedPage() {
  return <Shared embedded />
}

/** Other sites cannot keep cookies in a frame, so the pass is kept by the page. */
const passKey = (token: string) => `share ${token}`
function readPass(token: string): string | null {
  try {
    return sessionStorage.getItem(passKey(token))
  } catch {
    return null
  }
}

function Shared({ embedded }: { embedded: boolean }) {
  const { token = '' } = useParams({ strict: false })
  const [pass, setPass] = useState(() => readPass(token))
  const shared = useQuery(sharedQuery(token, pass))
  const { data, error } = shared
  const theme = data?.password_required === false && data.dashboard ? data.settings.theme : undefined
  useEffect(() => {
    if (theme !== 'light' && theme !== 'dark') return
    // Only for this page: what the visitor has chosen in the app stays.
    const root = document.documentElement.dataset
    const before = root.theme
    root.theme = theme
    return () => {
      if (before === undefined) delete root.theme
      else root.theme = before
    }
  }, [theme])
  let content
  if (data?.password_required && data.closed) {
    content = (
      <EmptyState isPage title="Nobody can open this link now">
        It needs a password, but has none. Ask the person who sent it for one.
      </EmptyState>
    )
  } else if (data?.password_required) {
    content = (
      <Unlock
        token={token}
        onOpen={(next) => {
          try {
            if (next !== null) sessionStorage.setItem(passKey(token), next)
          } catch {
            // It is asked for again after a reload.
          }
          setPass(next)
          // Without a pass the link needs no password any more.
          if (next === pass) void shared.refetch()
        }}
      />
    )
  } else if (data?.recording) {
    content = (
      <Suspense fallback={<LoadingState />}>
        <SharedRecording token={token} pass={pass} timezone={data.timezone} settings={data.settings} />
      </Suspense>
    )
  } else if (data) {
    content = (
      <ColorThemes themes={data.themes ?? NO_THEMES} usual={data.default_data_theme}>
        <Content token={token} pass={pass} data={data} embedded={embedded} />
      </ColorThemes>
    )
  } else if (error instanceof ApiError && error.status === 404) {
    content = (
      <EmptyState isPage title="This link does not work">
        It was switched off or replaced. Ask the person who sent it for a new one.
      </EmptyState>
    )
  } else if (error) content = <ErrorState isPage error={error} onRetry={() => void shared.refetch()} />
  else content = <LoadingState />
  return (
    <main className={embedded ? 'p-2' : 'mx-auto max-w-screen-2xl p-4 md:p-6'}>
      {/* Search engines must not list it. */}
      <meta name="robots" content="noindex" />
      {content}
    </main>
  )
}

function Unlock({ token, onOpen }: { token: string; onOpen: (pass: string | null) => void }) {
  const open = useMutation({
    mutationFn: (password: string) => unlock(token, password),
    onSuccess: ({ pass }) => onOpen(pass),
  })
  return (
    <div className="mx-auto mt-[10vh] max-w-sm rounded-lg border border-line bg-surface p-5">
      <title>Password needed · Analytics</title>
      <h1 className="mb-4 flex items-center gap-2 text-lg font-semibold">
        <Lock size={16} aria-hidden /> This page needs a password
      </h1>
      <Form<{ password: string }> error={open.error} onSubmit={({ password }) => open.mutate(password)}>
        <TextField label="Password" name="password" type="password" required autoComplete="off" />
        <Button type="submit" variant="primary" loading={open.isPending}>
          Open
        </Button>
      </Form>
    </div>
  )
}

const NO_THEMES: { id: number; colors: string[] }[] = []
const NO_COLORS: BreakdownColor[] = []

type OpenObject = Extract<SharedObject, { password_required: false }>

function Content({ token, pass, data, embedded }: { token: string; pass: string | null; data: OpenObject; embedded: boolean }) {
  const { dashboard, insight, timezone, settings } = data
  const title = dashboard ? dashboard.name || 'Dashboard' : insight ? insightName(insight) : ''
  const description = dashboard?.description ?? insight?.description
  const tiles = dashboard?.tiles ?? []
  const byId = new Map(tiles.map((tile) => [tile.id, tile]))
  const common = { token, pass, timezone }
  return (
    <>
      <title>{settings.whitelabel === true ? title : `${title} · Analytics`}</title>
      <header className={embedded || settings.noHeader === true ? 'sr-only' : 'pb-4'}>
        <h1 className="text-xl font-semibold wrap-anywhere">{title}</h1>
        {description && <p className="max-w-2xl text-muted">{description}</p>}
      </header>
      {insight && (
        <div style={{ height: `min(${heightOf(settings.detailed === true ? 9 : 6)}px, calc(100dvh - ${embedded ? 16 : 130}px))` }}>
          <SharedTile {...common} tile={0} insight={insight} color={null} legend={settings.legend !== false} detailed={settings.detailed === true} />
        </div>
      )}
      {dashboard &&
        (tiles.length === 0 ? (
          <EmptyState title="This dashboard is empty" />
        ) : (
          <WithTheme id={dashboard.data_color_theme_id} decides>
            <DashboardColors value={dashboard.breakdown_colors ?? NO_COLORS}>
              <GroupedGrid bands={bandsOf(placeTiles(tiles), tiles, showsTabs(dashboard.customization))} customization={dashboard.customization}>
                {(id) => {
                  const tile = byId.get(id)
                  if (!tile) return null
                  return tile.insight ? (
                    <SharedTile
                      {...common}
                      tile={id}
                      insight={tile.insight}
                      color={tile.color}
                      description={tile.show_description ? tile.insight.description : undefined}
                    />
                  ) : (
                    <PlainTile tile={tile} />
                  )
                }}
              </GroupedGrid>
            </DashboardColors>
          </WithTheme>
        ))}
    </>
  )
}

interface SharedTileProps {
  token: string
  pass: string | null
  tile: number
  insight: TileInsight
  color: string | null
  description?: string | undefined
  timezone: string
  legend?: boolean
  /** The numbers below the chart. */
  detailed?: boolean
}

function SharedTile({ legend, detailed, token, pass, tile, insight, color, description, timezone }: SharedTileProps) {
  const { ref, seen } = useWasSeen()
  const fresh = useQuery({ ...sharedTileQuery(token, pass, tile), enabled: seen })
  const stored = insight.last_refresh ? insight : null
  const failed = fresh.data?.query_error
  // What was there before is better than an error.
  const answer = failed || !fresh.data ? stored : fresh.data
  const name = insightName(insight)
  return (
    <div ref={ref} className="h-full">
      <TileFrame
        title={name}
        description={description}
        color={color}
        footer={
          answer?.last_refresh && (
            <p className="flex h-7 shrink-0 items-center gap-1 px-3 text-xs text-muted">
              <LossMark loss={insight.import_loss} />
              <TimeAgo value={answer.last_refresh} />
            </p>
          )
        }
      >
        {(height) => (
          <TileResult
            answer={answer}
            error={failed ? new Error('This insight cannot be calculated now.') : fresh.error}
            onRetry={() => void fresh.refetch()}
            insight={insight}
            name={name}
            height={height}
            timezone={timezone}
            legend={legend}
            detailed={detailed}
          />
        )}
      </TileFrame>
    </div>
  )
}
