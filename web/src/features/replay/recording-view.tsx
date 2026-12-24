import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import {
  Camera,
  CodeXml,
  Copy,
  Ellipsis,
  ExternalLink,
  FileJson,
  Globe,
  Link2,
  Lock,
  MessageSquare,
  PanelBottom,
  PanelRight,
  Share2,
  SmilePlus,
  SquareDashedMousePointer,
  Trash2,
  Waypoints,
} from 'lucide-react'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'

import { ApiError } from '@/api/request'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton, LinkButton } from '@/components/button'
import { Menu, MenuItem, MenuLink, MenuSeparator } from '@/components/menu'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { toast } from '@/components/toast'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'
import { eventLabel } from '@/lib/labels'
import { useIsPhone } from '@/lib/use-phone'

import {
  type Block,
  blocksQuery,
  consoleQuery,
  getSnapshots,
  propertiesQuery,
  type Recording,
  recordingQuery,
  recordingSettingsQuery,
  sessionEventsQuery,
} from './api'
import { mark } from './cache'
import { saveFile, takePicture, toExport } from './capture'
import { CommentBox, EmojiBox, useRemarks } from './comments'
import type { Filters } from './filters'
import { Overview } from './overview'
import { pauseEntries, type Sources, tabEntries } from './player/entries'
import { Inspector } from './player/inspector'
import { type ConsoleLine, consoleLines, errorMarkers, networkRequests } from './player/logs'
import { Notices } from './player/notices'
import { isWebAddress, pageAt, pagesOf } from './player/pages'
import { type Next, Player } from './player/player'
import type { Marker } from './player/timeline'
import { Waterfall } from './player/waterfall'
import { setPreferences, usePreferences } from './preferences'
import { DeleteDialog } from './recording-actions'
import { ResizeHandle } from './resize-handle'
import { PrivateShare, privateLink, PublicShare } from './sharing'
import { usePlayer } from './use-player'

/** So long somebody has to stay before a recording counts as watched. */
const WATCHED_AFTER = 3000

export interface RecordingViewProps {
  recordingId: string
  /** A time, such as that of an error. */
  at?: string | undefined
  /** Seconds after the start. */
  t?: number | undefined
  onNext?: (() => void) | undefined
  /** What comes next. */
  nextLabel?: string | undefined
  /** Without what is below, and without the tools for developers. */
  compact?: boolean
  /** Only the player, as on a screen on the wall. */
  bare?: boolean
  onDeleted?: (() => void) | undefined
  /** Shows and hides the list next to it. */
  onToggleList?: (() => void) | undefined
  onFilter?: ((change: Partial<Filters>) => void) | undefined
}

/** One recording with all that belongs to it. It fills its place. */
export function RecordingView(props: RecordingViewProps) {
  const { recordingId } = props
  const { team } = useCurrentProject()
  const recording = useQuery(recordingQuery(team.id, recordingId))
  const blocks = useQuery(blocksQuery(team.id, recordingId))
  const error = recording.error ?? blocks.error
  if (props.bare && error && !(recording.data && blocks.data)) return <Skipped run={props.onNext} />
  if (error instanceof ApiError && error.status === 404) {
    return (
      <EmptyState
        title="This recording does not exist"
        action={
          props.onNext ? (
            <Button onClick={props.onNext}>Next recording</Button>
          ) : (
            <LinkButton to="/project/$teamId/replay" params={{ teamId: team.id }}>
              All recordings
            </LinkButton>
          )
        }
      >
        It was deleted, has expired, or the session was not recorded.
      </EmptyState>
    )
  }
  if (error && !(recording.data && blocks.data)) {
    return <ErrorState error={error} onRetry={() => void Promise.all([recording.refetch(), blocks.refetch()])} />
  }
  if (!recording.data || !blocks.data) return <LoadingState label="Loading recording…" />
  return <Loaded {...props} key={recordingId} recording={recording.data} blocks={blocks.data} />
}

/** Nobody is there to press a button, so a recording that does not load is left out. */
function Skipped({ run }: { run: (() => void) | undefined }) {
  const latest = useRef(run)
  useEffect(() => {
    latest.current = run
  })
  useEffect(() => {
    const timer = setTimeout(() => latest.current?.(), 5000)
    return () => clearTimeout(timer)
  }, [])
  return <EmptyState title="This recording could not be loaded">The next one follows.</EmptyState>
}

type Drawer = 'comment' | 'emoji' | null

function Loaded(props: RecordingViewProps & { recording: Recording; blocks: Block[] }) {
  const { recording, blocks, at, t, onNext, nextLabel, compact = false, bare = false, onDeleted, onToggleList, onFilter } = props
  const { team } = useCurrentProject()
  const queryClient = useQueryClient()
  const { isDev, dock, dockWidth, dockHeight } = usePreferences()
  const begin = Date.parse(recording.start_time)
  // What is asked for by a time is shown from a second before, so that its cause can be seen.
  const absolute = at === undefined ? NaN : Date.parse(at) - 1000
  const { controller, state, screen, start, end } = usePlayer(
    (range, signal) => getSnapshots(team.id, recording.id, range, signal),
    recording,
    blocks,
    Number.isNaN(absolute) ? begin + (t ?? 0) * 1000 : absolute,
  )
  const events = useQuery(sessionEventsQuery(team.id, recording))
  const properties = useQuery(propertiesQuery(team.id, [recording.id]))
  const remarks = useRemarks(recording.id)
  const settings = useQuery({ ...recordingSettingsQuery(team.id), enabled: isDev && !compact && !bare, staleTime: 300_000 })
  // The player only has the messages of what it has loaded. The server has all of them.
  const messages = useQuery({ ...consoleQuery(team.id, recording.id, ''), enabled: isDev && !compact && !bare && !state.isComplete })
  const [drawer, setDrawer] = useState<Drawer>(null)
  const [isInspecting, setIsInspecting] = useState(false)
  const facts = properties.data?.[recording.id]
  const zone = facts?.$timezone === undefined ? undefined : String(facts.$timezone)
  const seconds = Math.max(0, Math.floor((state.time - begin) / 1000))

  // Also those that I know already: the watch history begins with the last one.
  useEffect(() => {
    // On a screen on the wall nobody has chosen it.
    if (bare) return
    const timer = setTimeout(() => {
      // Not worth a message: the mark is only a help.
      mark(queryClient, team.id, [recording.id], true).catch(() => undefined)
    }, WATCHED_AFTER)
    return () => clearTimeout(timer)
  }, [queryClient, team.id, recording.id, bare])
  const isOver = bare && (state.isEnded || state.error !== null)
  const goOn = useRef(onNext)
  useEffect(() => {
    goOn.current = onNext
  })
  useEffect(() => {
    if (!isOver) return
    const timer = setTimeout(() => goOn.current?.(), 1000)
    return () => clearTimeout(timer)
  }, [isOver])

  const recorded = useMemo(() => consoleLines(state.items), [state.items])
  const lines = useMemo(
    () =>
      state.isComplete
        ? recorded
        : (messages.data ?? []).map(({ time, level, message }, id): ConsoleLine => ({ id, time, level, text: message, trace: [] })),
    [state.isComplete, recorded, messages.data],
  )
  const requests = useMemo(() => networkRequests(state.items), [state.items])
  const tabs = useMemo(() => tabEntries(state.items), [state.items])
  const pauses = useMemo(() => pauseEntries(state.segments), [state.segments])
  const sources = useMemo<Sources>(() => ({ events: events.data ?? [], lines, requests, remarks, tabs, pauses }), [events.data, lines, requests, remarks, tabs, pauses])
  const markers = useMemo<Marker[]>(
    () => [
      ...(events.data ?? []).map(({ time, event, text }) => ({
        time,
        isError: event === '$exception',
        label: text ? `${eventLabel(event)}: ${text}` : eventLabel(event),
      })),
      ...errorMarkers(state.items).map((marker) => ({ ...marker, label: 'Console error' })),
      ...remarks.flatMap(({ time, text, isEmoji }) => (time === null ? [] : [{ time, isError: false, sign: isEmoji ? text : '💬', label: isEmoji ? 'Reaction' : text }])),
    ],
    [events.data, state.items, remarks],
  )

  const copyLink = (after: number) =>
    void copyText(privateLink(team.id, recording.id, after)).then(
      () => toast.success('Link copied'),
      (reason: Error) => toast.error('Could not copy the link', reason.message),
    )
  const show = (next: Drawer) => {
    if (document.fullscreenElement) void document.exitFullscreen()
    if (next === 'comment') controller.pause()
    setDrawer(drawer === next ? null : next)
  }
  const picture = () => {
    const frame = screen.current?.querySelector('iframe')
    if (!frame) return void toast.error('There is nothing to see yet')
    controller.pause()
    takePicture(frame).then(
      (blob) => {
        saveFile(`recording-${recording.id}-${seconds}s.png`, blob)
        toast.success('Screenshot saved', 'Pictures from other servers are not in it.')
      },
      (reason: Error) => toast.error('Could not take a screenshot', reason.message),
    )
  }
  const inspect = () => {
    if (!isInspecting) controller.pause()
    setIsInspecting(!isInspecting)
  }
  const hasTools = !compact && !bare
  const next: Next | undefined = onNext && { run: onNext, label: nextLabel }
  const player = (
    <Player
      fills
      isBare={bare}
      controller={controller}
      state={state}
      screen={screen}
      start={start}
      end={end}
      markers={markers}
      zone={zone}
      next={next}
      isInspecting={isInspecting}
      keys={bare ? {} : { c: () => show('comment'), e: () => show('emoji'), s: picture, t: onToggleList }}
      bar={
        !bare && (
          <TopBar
            recording={recording}
            blocks={blocks}
            controls={{ follow: (id) => controller.follow(id), followed: state.followed }}
            page={<PageAddress items={state.items} windowId={state.windowId} time={state.time} />}
            seconds={seconds}
            hasTools={hasTools}
            onDeleted={onDeleted}
          />
        )
      }
      drawer={
        drawer === 'comment' ? (
          <CommentBox sessionId={recording.id} start={begin} seconds={seconds} onClose={() => setDrawer(null)} />
        ) : (
          drawer === 'emoji' && <EmojiBox sessionId={recording.id} start={begin} seconds={seconds} onClose={() => setDrawer(null)} />
        )
      }
      inspect={
        hasTools &&
        isDev && (
          <Button
            size="sm"
            variant={isInspecting ? 'secondary' : 'ghost'}
            aria-pressed={isInspecting}
            title="Stops the player, so that the tools of your browser can look into the page"
            icon={<SquareDashedMousePointer size={14} aria-hidden />}
            onClick={inspect}
          >
            Inspect DOM
          </Button>
        )
      }
      tools={
        !bare && (
          <>
            <IconButton size="sm" label="Comment (C)" icon={<MessageSquare size={16} aria-hidden />} onClick={() => show('comment')} />
            <IconButton size="sm" label="React with an emoji (E)" icon={<SmilePlus size={16} aria-hidden />} onClick={() => show('emoji')} />
            <IconButton size="sm" label="Screenshot (S)" icon={<Camera size={16} aria-hidden />} onClick={picture} />
          </>
        )
      }
    />
  )
  // Half of a phone is too narrow for a line of it, and too low for the player. There one scrolls to it.
  const isPhone = useIsPhone()
  const isSide = dock !== 'bottom' && !isPhone
  return (
    <div className={cx('flex h-full min-h-0 w-full min-w-0', isDev && hasTools && !isSide && 'flex-col', isDev && hasTools && isPhone && 'overflow-y-auto')}>
      <div className={cx('flex min-w-0 flex-col', isDev && hasTools && isPhone ? 'h-[calc(100%-2.75rem)] shrink-0' : 'min-h-0 flex-1')}>
        <div className="px-2 pt-2 empty:hidden has-[>div:empty]:hidden">
          <Notices state={state} blocks={blocks}>
            {recording.ongoing && !bare && <Banner>This session may still go on. Load the page again to see more of it.</Banner>}
            {isInspecting && <Banner>The player stands still. Right-click the page and choose “Inspect” to look into it.</Banner>}
          </Notices>
        </div>
        {player}
        {hasTools && (
          <Overview
            recording={recording}
            properties={facts}
            items={state.items}
            remarks={remarks}
            onSeek={(time) => controller.seek(time)}
            onFilter={onFilter}
          />
        )}
      </div>
      {isDev && hasTools && (
        <>
          {!isPhone && (
            <ResizeHandle
              label="Size of the inspector"
              direction={isSide ? 'left' : 'up'}
              size={isSide ? dockWidth : dockHeight}
              min={isSide ? 280 : 160}
              max={() => (isSide ? window.innerWidth : window.innerHeight) / 2}
              onChange={(size) => setPreferences(isSide ? { dockWidth: size } : { dockHeight: size })}
            />
          )}
          <aside
            aria-label="Dev mode"
            className={cx('min-h-0 min-w-0 shrink-0 bg-surface', isSide ? 'max-w-[50%] border-l border-line' : 'border-t border-line', !isSide && !isPhone && 'max-h-[50%]')}
            style={isSide ? { width: dockWidth } : isPhone ? { height: '80%' } : { height: dockHeight }}
          >
            <Dock>
              {(tab) =>
                tab === 'network' ? (
                  <Waterfall requests={requests} start={start} time={state.time} isComplete={state.isComplete} onSeek={(time) => controller.seek(time)} />
                ) : (
                  <Inspector
                    sessionId={recording.id}
                    sources={sources}
                    isLoading={events.isPending}
                    error={events.error}
                    state={state}
                    start={start}
                    zone={zone}
                    capturesConsole={settings.data && settings.data.settings.capture_console_log_opt_in === true}
                    capturesNetwork={settings.data && settings.data.settings.capture_performance_opt_in === true}
                    onSeek={(time) => controller.seek(time)}
                    onCopyLink={(time) => copyLink(Math.max(0, Math.floor((time - begin) / 1000)))}
                  />
                )
              }
            </Dock>
          </aside>
        </>
      )}
    </div>
  )
}

function Dock({ children }: { children: (tab: 'inspector' | 'network') => ReactNode }) {
  const { devTab, dock } = usePreferences()
  const isPhone = useIsPhone()
  const isSide = dock !== 'bottom'
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex items-center justify-between border-b border-line pr-1 pl-3">
        <div className="[&_[role=tablist]]:border-0 [&_[role=tabpanel]]:hidden">
          <Tabs<'inspector' | 'network'>
            label="Dev mode"
            value={devTab === 'network' ? 'network' : 'inspector'}
            onChange={(next) => setPreferences({ devTab: next })}
            tabs={[
              { value: 'inspector', label: 'Inspector', content: null },
              { value: 'network', label: 'Network', content: null },
            ]}
          />
        </div>
        {!isPhone && (
          <IconButton
            size="sm"
            label={isSide ? 'Dock to bottom' : 'Dock to right'}
            icon={isSide ? <PanelBottom size={14} aria-hidden /> : <PanelRight size={14} aria-hidden />}
            onClick={() => setPreferences({ dock: isSide ? 'bottom' : 'right' })}
          />
        )}
      </div>
      <div className="min-h-0 flex-1">{children(devTab === 'network' ? 'network' : 'inspector')}</div>
    </div>
  )
}

/** The page that was open at this time. */
function PageAddress({ items, windowId, time }: { items: Parameters<typeof pagesOf>[0]; windowId: string | null; time: number }) {
  const pages = useMemo(() => pagesOf(items), [items])
  const url = pageAt(pages, windowId, time)
  if (url === null) return <span className="min-w-0 flex-1" />
  const copy = () =>
    void copyText(url).then(
      () => toast.success('Address copied'),
      (reason: Error) => toast.error('Could not copy the address', reason.message),
    )
  return (
    <span className="flex min-w-0 flex-1 items-center gap-1">
      <IconButton size="sm" label="Copy the address of the page" icon={<Copy size={14} aria-hidden />} onClick={copy} />
      {isWebAddress(url) ? (
        <a href={url} target="_blank" rel="noopener noreferrer nofollow" title={url} className="min-w-0 truncate text-xs text-muted hover:text-text hover:underline">
          {url}
        </a>
      ) : (
        <span title={url} className="min-w-0 truncate text-xs text-muted">
          {url}
        </span>
      )}
    </span>
  )
}

interface TopBarProps {
  recording: Recording
  blocks: readonly Block[]
  controls: { follow: (windowId: string | null) => void; followed: string | null }
  page: ReactNode
  seconds: number
  hasTools: boolean
  onDeleted: (() => void) | undefined
}

const USER = 'user'

function TopBar({ recording, blocks, controls, page, seconds, hasTools, onDeleted }: TopBarProps) {
  const { team } = useCurrentProject()
  const navigate = useNavigate()
  const { isDev, floats } = usePreferences()
  const [dialog, setDialog] = useState<'private' | 'public' | 'delete' | null>(null)
  const [isExporting, setIsExporting] = useState(false)
  const windows = useMemo(() => [...new Set(blocks.map(({ window_id }) => window_id))], [blocks])
  const close = () => setDialog(null)
  const save = () => {
    setIsExporting(true)
    getSnapshots(team.id, recording.id, { start: null, end: null }, new AbortController().signal)
      .then((lines) => saveFile(`export-${recording.id}.json`, toExport(recording.id, lines)))
      .catch((reason: Error) => toast.error('Could not export the recording', reason.message))
      .finally(() => setIsExporting(false))
  }
  const open = (target: '_self' | '_blank') => {
    if (target === '_blank') window.open(privateLink(team.id, recording.id, seconds), '_blank', 'noopener')
    else void navigate({ to: '/project/$teamId/replay/$sessionId', params: { teamId: team.id, sessionId: recording.id }, search: { t: seconds || undefined } })
  }
  return (
    <div className="flex items-center gap-1 border-b border-line px-2 py-1">
      <span title={windows.length > 1 ? undefined : 'There is only one window'}>
        <Select
          inline
          aria-label="Window"
          disabled={windows.length <= 1}
          value={controls.followed ?? USER}
          onChange={(value) => controls.follow(value === USER ? null : value)}
          options={[
            { value: USER, label: 'Follow the user' },
            ...windows.map((value, index) => ({ value, label: `Follow window ${index + 1}` })),
          ]}
        />
      </span>
      {page}
      <Menu align="end" trigger={<Button size="sm" variant="ghost" icon={<Share2 size={14} aria-hidden />}>Share</Button>}>
        <MenuItem icon={<Link2 size={14} aria-hidden />} onSelect={() => open('_self')}>
          Open on its own page
        </MenuItem>
        <MenuItem icon={<ExternalLink size={14} aria-hidden />} onSelect={() => open('_blank')}>
          Open in new browser tab
        </MenuItem>
        <MenuSeparator />
        <MenuItem icon={<Lock size={14} aria-hidden />} onSelect={() => setDialog('private')}>
          Share private link
        </MenuItem>
        <MenuItem icon={<Globe size={14} aria-hidden />} onSelect={() => setDialog('public')}>
          Share public link
        </MenuItem>
      </Menu>
      <Menu align="end" trigger={<IconButton size="sm" label="More actions" loading={isExporting} icon={<Ellipsis size={14} aria-hidden />} />}>
        <MenuItem icon={<FileJson size={14} aria-hidden />} onSelect={save}>
          Export as .json
        </MenuItem>
        <MenuItem icon={<PanelBottom size={14} aria-hidden />} onSelect={() => setPreferences({ floats: !floats })}>
          {floats ? 'Pin controls below recording' : 'Float controls over recording'}
        </MenuItem>
        <MenuLink
          icon={<Waypoints size={14} aria-hidden />}
          link={{
            to: '/project/$teamId/traces',
            params: { teamId: team.id },
            search: { session: recording.id, from: recording.start_time, to: recording.end_time },
          }}
        >
          View traces
        </MenuLink>
        <MenuSeparator />
        <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => setDialog('delete')}>
          Delete recording
        </MenuItem>
      </Menu>
      {hasTools && (
        <Button size="sm" variant={isDev ? 'secondary' : 'ghost'} aria-pressed={isDev} icon={<CodeXml size={14} aria-hidden />} onClick={() => setPreferences({ isDev: !isDev })}>
          Dev mode
        </Button>
      )}
      {dialog === 'private' && <PrivateShare open sessionId={recording.id} seconds={seconds} onClose={close} />}
      {dialog === 'public' && <PublicShare open sessionId={recording.id} seconds={seconds} onClose={close} />}
      <DeleteDialog
        ids={[recording.id]}
        open={dialog === 'delete'}
        onOpenChange={(isOpen) => !isOpen && close()}
        onDeleted={() => (onDeleted ? onDeleted() : void navigate({ to: '/project/$teamId/replay', params: { teamId: team.id } }))}
      />
    </div>
  )
}
