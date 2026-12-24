import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link, useNavigate } from '@tanstack/react-router'
import { ChartLine, Image, LayoutDashboard, List, ListFilter, Minimize, MousePointerClick, Plus, Rows3, Share2, Type, Undo2, X } from 'lucide-react'
import { lazy, type ReactNode, Suspense, useEffect, useMemo, useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import type { QueryNode, QuerySpec } from '@/api/query'
import { ApiError } from '@/api/request'
import { NotFound } from '@/app/root'
import { useTeamId } from '@/app/session'
import { StarButton, useRecent } from '@/app/star'
import { BackLink } from '@/components/back-link'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { SceneHeader } from '@/components/scene'
import { EmptyState, ErrorState, LoadingState, Skeleton } from '@/components/states'
import { toast } from '@/components/toast'
import { SubscriptionButton } from '@/features/alerts/subscription-button'
import { type InsightChanges, updateInsight } from '@/features/insights/api'
import { type BreakdownColor, DashboardColors } from '@/features/insights/breakdown-colors'
import { WithTheme } from '@/features/insights/themes'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'
import { useShortcut } from '@/lib/shortcuts'

import {
  asNewTile,
  conditionParts,
  copyTile,
  type Dashboard,
  type DashboardChange,
  type DashboardFilters,
  dashboardQuery,
  dashboardsKey,
  duplicateTile,
  moveTile,
  type Tile,
  type TileChange,
  type TileInsight,
  tileSpec,
  updateDashboard,
  type VariableValues,
} from './api'
import { ColorsDialog } from './colors-dialog'
import { CustomizeMenu, KEYS, KeysHelp } from './customize'
import { DashboardPanel, type PanelAction } from './dashboard-panel'
import {
  AddInsightDialog,
  ButtonDialog,
  CopyToProjectDialog,
  DeleteDialog,
  DeleteInsightDialog,
  DuplicateDialog,
  GroupDialog,
  PickDashboardDialog,
  RenameTileDialog,
  useRestore,
} from './dialogs'
import { DisplayDialog } from './display-options'
import { AdvancedFilters, completeFilters, DashboardBreakdown, DashboardDates, FiltersPicker, IntervalPicker, unsavedFilters, VariablesBar } from './filter-bar'
import { type GroupAction, GroupedGrid } from './grouped-grid'
import { type Band, bandsOf, groupOf, showsTabs, stack } from './groups'
import { ImageDialog } from './image-dialog'
import { InsightTile, useRefreshAll } from './insight-tile'
import { closeGaps, compactionOf, placeTiles } from './layout'
import { insightName, tileName } from './names'
import { OverrideDialog } from './override-dialog'
import { readPicture } from './picture'
import { PlainTile } from './plain-tile'
import { QuickFilterBar, quickProperties, QuickFiltersDialog, readChoices, useQuickFilters, writeChoices } from './quick-filters'
import { RefreshControl, useAutoRefresh } from './refresh-control'
import type { ResultFilter } from './result-filter'
import type { DashboardSearch, TileType } from './routes'
import { SharingDialog } from './sharing-dialog'
import { SaveTemplateDialog } from './templates-dialog'
import { TextDialog } from './text-dialog'
import { LoadsAll, TileFrame } from './tile'
import { TileMenu, type TileMenuAction } from './tile-menu'
import { exportDashboard, exportTile, type TileTools } from './tile-tools'
import { UnsavedFilters } from './unsaved-filters'
import { useLayout } from './use-layout'
import { AddWidgetsDialog, WidgetDialog } from './widgets'

const ManageAlerts = lazy(async () => ({ default: (await import('@/features/alerts/manage-alerts')).ManageAlerts }))
const ManageSubscriptions = lazy(async () => ({ default: (await import('@/features/alerts/manage-subscriptions')).ManageSubscriptions }))

const route = getRouteApi('/signed-in/project/$teamId/dashboard/$dashboardId')
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)

export function DashboardPage() {
  const teamId = useTeamId()
  const { dashboardId } = route.useParams()
  const dashboard = useQuery(dashboardQuery(teamId, dashboardId))
  if (dashboard.data) return <DashboardView key={dashboardId} dashboard={dashboard.data} />
  if (dashboard.error instanceof ApiError && dashboard.error.status === 404) return <NotFound />
  if (dashboard.error) return <ErrorState isPage error={dashboard.error} onRetry={() => void dashboard.refetch()} />
  return <LoadingState label="Loading the dashboard…" />
}

const NO_COLORS: BreakdownColor[] = []
/** From this many insights on, filters wait for a click, since each change calculates all of them. */
const MANY_INSIGHTS = 35
/** How long a tile that somebody was sent to is marked. */
const MARKED_MS = 4000

/** What is open over the page. Tiles go by their number, as they change while it is open. */
type Open =
  | { what: 'share' | 'duplicate' | 'project' | 'delete' | 'colors' | 'quick filters' | 'template' }
  | { what: 'subscriptions'; start?: number | 'new' | undefined }
  | { what: 'insight' | 'widgets'; group: string | null }
  /** Without a tile it is a new one, for that group. */
  | { what: 'text' | 'image' | 'button'; tile: number | null; group: string | null }
  | { what: 'widget' | 'rename' | 'override' | 'display' | 'alerts' | 'delete insight'; tile: number }
  | { what: 'pick'; tile: number; keep: boolean }
  /** With a tile, it goes into the new group. */
  | { what: 'new group'; tile: number | null }
  | { what: 'rename group'; group: string }
  | { what: 'copy group'; group: string }

const NEW_TILES: Record<TileType, Open> = {
  text: { what: 'text', tile: null, group: null },
  image: { what: 'image', tile: null, group: null },
  button: { what: 'button', tile: null, group: null },
  widget: { what: 'widgets', group: null },
  insight: { what: 'insight', group: null },
}

const editOf = (tile: Tile): Open | null =>
  tile.button_tile
    ? { what: 'button', tile: tile.id, group: null }
    : tile.widget
      ? { what: 'widget', tile: tile.id }
      : tile.text
        ? { what: readPicture(tile.text.body) ? 'image' : 'text', tile: tile.id, group: null }
        : null

/** What the address asks to be opened, and the tile it leads to. */
function targetOf({ open, subscription, tile, tileType = 'text', highlightInsightId }: DashboardSearch, tiles: readonly Tile[]): { open: Open | null; tile: number | null } {
  if (open === 'sharing') return { open: { what: 'share' }, tile: null }
  if (open === 'subscriptions') return { open: { what: 'subscriptions', start: subscription === 'new' ? 'new' : Number(subscription) || undefined }, tile: null }
  if (tile === 'new') return { open: NEW_TILES[tileType], tile: null }
  const found = tiles.find(({ id, insight }) => (tile !== undefined ? String(id) === tile : highlightInsightId !== undefined && insight?.short_id === highlightInsightId))
  return { open: found && tile !== undefined ? editOf(found) : null, tile: found?.id ?? null }
}

/** Filters and variables: what the address says, or what is saved. */
function useOverrides(dashboard: Dashboard) {
  const search = route.useSearch()
  const navigate = route.useNavigate()
  /** A filter is a step in the history, so that Back brings the one before. Everything else is not. */
  const set = (next: Partial<DashboardSearch>, isStep = false) => void navigate({ search: (before) => ({ ...before, ...next }), replace: !isStep })
  const filters = search.filters ?? dashboard.filters
  const variables = search.variables ?? dashboard.variables
  return {
    search,
    filters,
    variables,
    isChanged: !same(completeFilters(filters), completeFilters(dashboard.filters)) || !same(variables, dashboard.variables),
    // A row that is not finished changes no number, so there is nothing to go back to.
    setFilters: (next: DashboardFilters) => set({ filters: next }, !same(completeFilters(next), completeFilters(filters))),
    setVariables: (next: VariableValues) => set({ variables: next }, true),
    reset: () => set({ filters: undefined, variables: undefined }, true),
    set,
  }
}

export function DashboardView({ dashboard }: { dashboard: Dashboard }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const navigate = useNavigate()
  const overrides = useOverrides(dashboard)
  const { search, set } = overrides
  const { tiles, customization } = dashboard
  const query = dashboardQuery(teamId, dashboard.id)
  const layout = useLayout(teamId, dashboard.id)
  const [target] = useState(() => targetOf(search, tiles))
  const [open, setOpen] = useState<Open | null>(target.open)
  const [marked, setMarked] = useState<number | null>(target.tile)
  /** Where a tile went, with a way there. */
  const [sent, setSent] = useState<{ id: number; name: string; text: string } | null>(null)
  const [exporting, setExporting] = useState<'png' | 'pdf' | null>(null)
  const [picker, setPicker] = useState<'dates' | 'filters' | null>(null)
  const sheet = useRef<HTMLDivElement>(null)
  const name = dashboard.name || 'Untitled'
  useRecent('dashboard', String(dashboard.id), name)

  // The address has done its work. A reload would open it again.
  const isTarget = search.open !== undefined || search.tile !== undefined || search.highlightInsightId !== undefined
  useEffect(() => {
    if (!isTarget) return
    const tile = tiles.find(({ id }) => id === target.tile)
    const tab = tile && showsTabs(customization) ? { tab: tile.group_key ?? 'none' } : {}
    set({ open: undefined, subscription: undefined, tile: undefined, tileType: undefined, highlightInsightId: undefined, ...tab })
    // eslint-disable-next-line react-hooks/exhaustive-deps -- once, for what the page was opened with
  }, [])

  useEffect(() => {
    if (marked === null) return
    // A new tile has its place only after the next drawing.
    const frame = requestAnimationFrame(() => sheet.current?.querySelector(`[data-tile="${marked}"]`)?.scrollIntoView({ block: 'center', behavior: 'smooth' }))
    const timer = setTimeout(() => setMarked(null), MARKED_MS)
    return () => {
      cancelAnimationFrame(frame)
      clearTimeout(timer)
    }
  }, [marked])

  // --- Where the tiles stand -------------------------------------------------------------------

  const full = search.full === true
  useFullScreen(full, () => set({ full: undefined }))
  const editing = !full
  const tabs = showsTabs(customization)
  const groups = customization?.groups ?? {}
  // Groups take the whole width, so the places are those that people see.
  const bands = useMemo(
    () => bandsOf(placeTiles(tiles), tiles, tabs, editing ? Object.keys(customization?.groups ?? {}) : []),
    [tiles, tabs, editing, customization?.groups],
  )
  const byId = new Map(tiles.map((tile) => [tile.id, tile]))

  // --- Changes ---------------------------------------------------------------------------------

  /** Shows what the server has answered. It has no results, and what is shown stays as it is. */
  const show = (next: Dashboard) => {
    const known = client.getQueryData<Dashboard>(query.queryKey)?.tiles ?? tiles
    const before = new Map(known.map((tile) => [tile.id, tile.insight]))
    const merged = next.tiles.map((tile) => ({ ...tile, insight: tile.insight && { ...before.get(tile.id), ...tile.insight } }))
    client.setQueryData(query.queryKey, layout.withWaiting({ ...next, tiles: merged }))
    const added = next.tiles.filter(({ id }) => !before.has(id))
    if (added.length > 0) {
      setMarked(added[0]!.id)
      // Nobody would see it in a tab that is not open. An Undo can also come from another page, which stays.
      if (showsTabs(next.customization) && sheet.current) set({ tab: added[0]!.group_key ?? 'none' })
    }
    void client.invalidateQueries({ queryKey: [...dashboardsKey(teamId), 'list'] })
    void client.invalidateQueries({ queryKey: [...dashboardsKey(teamId), 'home'] })
  }
  const change = useMutation({
    mutationFn: (body: DashboardChange) => updateDashboard(teamId, dashboard.id, body),
    onSuccess: show,
  })
  const changeInsight = useMutation({
    mutationFn: ({ insight, body }: { insight: TileInsight; body: InsightChanges }) => updateInsight(teamId, insight.short_id, body),
    onSuccess: ({ name: called, description, query: asked }, { insight, body }) => {
      client.setQueryData<Dashboard>(query.queryKey, (now) => {
        if (!now) return now
        // The stored result belongs to the query of before.
        const next = { name: called, description, ...(asked && { query: asked }), ...(body.query && { result: undefined, last_refresh: null }) }
        return { ...now, tiles: now.tiles.map((tile) => (tile.insight?.id === insight.id ? { ...tile, insight: { ...tile.insight, ...next } } : tile)) }
      })
      void client.invalidateQueries({ queryKey: ['insights', teamId] })
    },
  })
  /** A dialog that is open shows the error itself. */
  const save = (body: DashboardChange, onSuccess?: () => void) =>
    change.mutate(body, {
      onSuccess: () => onSuccess?.(),
      onError: (error) => {
        if (open === null || open.what === 'insight') toast.error('This could not be saved', error.message)
      },
    })
  const saveTile = (tile: TileChange, onSuccess?: () => void) => save({ tiles: [tile] }, onSuccess)
  const undoChange = (body: DashboardChange) => async () => show(await updateDashboard(teamId, dashboard.id, body))

  const removeTile = (tile: Tile) =>
    saveTile({ id: tile.id, deleted: true }, () => toast.undo(`${tileName(tile)} has been removed from this dashboard`, undoChange({ tiles: [asNewTile(tile)] })))
  const restore = useRestore()
  const remove = useMutation({
    mutationFn: (withInsights: boolean) => updateDashboard(teamId, dashboard.id, { deleted: true, ...(withInsights && { delete_insights: true }) }),
    onSuccess: async () => {
      await navigate({ to: '/project/$teamId/dashboard', params: { teamId } })
      await client.invalidateQueries({ queryKey: dashboardsKey(teamId) })
      toast.undoable('Dashboard deleted', () => restore.mutate([dashboard.id]))
    },
  })
  const deleteInsight = useMutation({
    mutationFn: (insight: TileInsight) => updateInsight(teamId, insight.short_id, { deleted: true }),
    onSuccess: async (_, insight) => {
      setOpen(null)
      const again = () => Promise.all([client.invalidateQueries({ queryKey: dashboardsKey(teamId) }), client.invalidateQueries({ queryKey: ['insights', teamId] })])
      await again()
      toast.undo(`${insightName(insight)} was deleted`, () => updateInsight(teamId, insight.short_id, { deleted: false }).then(again))
    },
  })
  const duplicate = useMutation({
    mutationFn: (tile: number) => duplicateTile(teamId, dashboard.id, tile),
    onSuccess: show,
    onError: (error) => toast.error('This could not be duplicated', error.message),
  })
  const send = useMutation({
    mutationFn: ({ tile, to, keep }: { tile: number; to: { id: number; name: string }; keep: boolean }) => (keep ? copyTile : moveTile)(teamId, dashboard.id, tile, to.id),
    onSuccess: async (_, { tile, to, keep }) => {
      const original = tiles.find(({ id }) => id === tile)
      const moved = tileName(original ?? { text: null, insight: null })
      const all = () => client.invalidateQueries({ queryKey: dashboardsKey(teamId) })
      setOpen(null)
      setSent({ ...to, text: `${moved} was ${keep ? 'copied' : 'moved'} to` })
      await all()
      if (keep || !original) return
      const { layouts, group_key = null } = original
      toast.undo(`${moved} was moved`, async () => {
        await moveTile(teamId, to.id, tile, dashboard.id)
        // It comes back without a place.
        await updateDashboard(teamId, dashboard.id, { tiles: [{ id: tile, layouts, group_key }] })
        setSent(null)
        await all()
      })
    },
    onError: (error) => {
      if (open === null) toast.error('This could not be sent there', error.message)
    },
  })
  const copyGroup = useMutation({
    mutationFn: async ({ group, to }: { group: string; to: { id: number; name: string } }) => {
      const there = await client.fetchQuery({ ...dashboardQuery(teamId, to.id), staleTime: 0 })
      const present = new Set(there.tiles.map(({ insight }) => insight?.id))
      const end = Math.max(0, ...placeTiles(there.tiles).map(({ y, h }) => y + h))
      const band = bands.find((item) => item.group === group)
      const key = newKey()
      // An insight stands on a dashboard once. One that is there already stays where it is.
      const copies = (band?.places ?? []).flatMap(({ id, x, y, w, h }) => {
        const tile = byId.get(id)
        return !tile || (tile.insight && present.has(tile.insight.id)) ? [] : [{ ...asNewTile(tile), group_key: key, layouts: { sm: { x, y: y + end, w, h } } }]
      })
      if (copies.length === 0) throw new Error('All insights of this group are on that dashboard already.')
      return updateDashboard(teamId, to.id, { groups: { ...there.customization?.groups, [key]: groups[group] ?? {} }, tiles: copies })
    },
    onSuccess: async (_, { group, to }) => {
      setOpen(null)
      setSent({ ...to, text: `The group ${groupOf(customization, group).title} was copied to` })
      await client.invalidateQueries({ queryKey: dashboardsKey(teamId) })
    },
  })

  /** Without the errors of before in the next dialog. */
  const close = () => {
    setOpen(null)
    change.reset()
    changeInsight.reset()
    send.reset()
    copyGroup.reset()
    deleteInsight.reset()
    remove.reset()
  }

  // --- What the tiles show ---------------------------------------------------------------------

  const filters = completeFilters(overrides.filters)
  const { variables } = overrides
  const waitsForClick = tiles.filter(({ insight }) => insight).length >= MANY_INSIGHTS
  /** What a large dashboard is calculated with, until somebody asks for the new filters. */
  const [held, setHeld] = useState({ filters, variables })
  const used = waitsForClick ? held : { filters, variables }
  const quickFilters = useQuickFilters(dashboard.quick_filter_ids)
  const choices = readChoices(search.quick_filters)
  const quick = quickProperties(quickFilters ?? [], choices)
  // Numbers without a filter that is in the address would be wrong, so the tiles wait for it.
  const waits = quickFilters === undefined && Object.keys(choices).length > 0
  const { result } = search
  const specsKey = JSON.stringify([used, quick, result ?? null])
  const specs = useMemo(() => {
    const [now, picked, one] = JSON.parse(specsKey) as [typeof used, typeof quick, ResultFilter | null]
    // What is picked at the top is on top of the filters, and is not saved with them.
    const more = (extra: typeof quick): DashboardFilters =>
      extra.length === 0 ? now.filters : { ...now.filters, properties: [...conditionParts(now.filters.properties), ...extra] as typeof quick }
    return new Map(
      tiles.map((tile) => [tile.id, waits ? null : tileSpec(tile, more([...picked, ...(one && one.tile !== tile.id ? one.properties : [])]), now.variables)] as const),
    )
  }, [tiles, specsKey, waits])
  const auto = useAutoRefresh(search.refresh, () => set({ refresh: undefined }))
  const refresh = useRefreshAll(
    teamId,
    [...specs.values()].filter((spec): spec is QuerySpec => spec !== null),
    auto.minutes === 0 ? undefined : auto.minutes,
  )
  const isAsSaved = same([used.filters, used.variables], [completeFilters(dashboard.filters), dashboard.variables]) && quick.length === 0 && !result
  const changes = unsavedFilters({ filters: overrides.filters, variables }, dashboard)

  // --- What the menus do -----------------------------------------------------------------------

  const act = (tile: Tile, action: TileMenuAction, tools?: TileTools) => {
    switch (action.do) {
      case 'edit':
        return setOpen(editOf(tile))
      case 'rename':
      case 'override':
      case 'display':
      case 'alerts':
        return setOpen({ what: action.do, tile: tile.id })
      case 'delete':
        return setOpen({ what: 'delete insight', tile: tile.id })
      case 'group':
        return setOpen({ what: 'new group', tile: tile.id })
      case 'pick':
        return setOpen({ what: 'pick', tile: tile.id, keep: action.keep })
      case 'duplicate':
        return duplicate.mutate(tile.id)
      case 'remove':
        return removeTile(tile)
      case 'send':
        return send.mutate({ tile: tile.id, to: { id: action.to.id, name: action.to.name }, keep: action.keep })
      case 'export':
        return void (tools && exportTile(tools, action.as))
      case 'change':
        return saveTile({ id: tile.id, ...action.change })
      case 'link':
        return void copyText(`${window.location.origin}/project/${teamId}/insights/${tile.insight?.short_id ?? ''}`).then(
          () => toast.success('Link copied'),
          () => toast.error('Could not copy', 'The browser did not allow it.'),
        )
      case 'place': {
        const tidy = compactionOf(customization) === 'vertical' ? closeGaps : (places: Band['places']) => places
        // Only among those that stand together: the others are in another group.
        const next = bands.map((band) => (band.places.some(({ id }) => id === tile.id) ? { ...band, places: tidy(action.places(band.places)) } : band))
        return layout.move(stack(next))
      }
    }
  }
  const changeGroup = (key: string, action: GroupAction) => {
    if (action.do === 'rename') return setOpen({ what: 'rename group', group: key })
    if (action.do === 'copy') return setOpen({ what: 'copy group', group: key })
    if (action.do === 'change') return save({ groups: { ...groups, [key]: { ...groups[key], ...action.change } } })
    const { [key]: _, ...others } = groups
    save({ groups: others, tiles: tiles.filter(({ group_key }) => group_key === key).map(({ id }) => ({ id, group_key: null })) })
  }

  // --- Pictures of the whole dashboard ---------------------------------------------------------

  // Every tile loads first. A moment without a request means that all of them have what they asked for.
  const isReady = exporting !== null && !refresh.isRefreshing
  useEffect(() => {
    if (!isReady || exporting === null) return
    const timer = setTimeout(() => void exportDashboard(sheet.current, name, exporting).finally(() => setExporting(null)), 1000)
    return () => clearTimeout(timer)
  }, [isReady, exporting, name])

  const panelAction = (action: PanelAction) => {
    if (action === 'png' || action === 'pdf') return setExporting(action)
    if (action === 'full') return set({ full: true })
    if (action === 'pin') return save({ pinned: !dashboard.pinned })
    setOpen({ what: action })
  }

  // --- Keys ------------------------------------------------------------------------------------

  const keys = { group: 'Dashboard', enabled: editing }
  useShortcut(KEYS.refresh, 'Refresh', refresh.refreshAll, { group: 'Dashboard' })
  useShortcut(KEYS.dates, 'Change the dates', () => setPicker('dates'), { group: 'Dashboard' })
  useShortcut(KEYS.filters, 'Add a filter', () => setPicker('filters'), { group: 'Dashboard' })
  useShortcut(KEYS.insight, 'Add an insight', () => setOpen(NEW_TILES.insight), keys)
  useShortcut(KEYS.text, 'Add a text', () => setOpen(NEW_TILES.text), keys)
  useShortcut(KEYS.undo, 'Undo a change of the layout', layout.undo, { ...keys, enabled: editing && layout.canUndo })
  useShortcut(KEYS.redo, 'Do it again', layout.redo, { ...keys, enabled: editing && layout.canRedo })

  /** What can be put on the dashboard, or into one of its groups. */
  const newTiles = (group: string | null): ReactNode => (
    <>
      <MenuItem icon={<ChartLine size={14} aria-hidden />} onSelect={() => setOpen({ what: 'insight', group })}>
        Charts
      </MenuItem>
      <MenuItem icon={<Type size={14} aria-hidden />} onSelect={() => setOpen({ what: 'text', tile: null, group })}>
        Text
      </MenuItem>
      <MenuItem icon={<Image size={14} aria-hidden />} onSelect={() => setOpen({ what: 'image', tile: null, group })}>
        Image
      </MenuItem>
      <MenuItem icon={<MousePointerClick size={14} aria-hidden />} onSelect={() => setOpen({ what: 'button', tile: null, group })}>
        Button
      </MenuItem>
      <MenuItem icon={<List size={14} aria-hidden />} onSelect={() => setOpen({ what: 'widgets', group })}>
        Widget
      </MenuItem>
    </>
  )
  const isEmpty = tiles.length === 0
  const share = (
    <Button icon={<Share2 size={14} aria-hidden />} onClick={() => setOpen({ what: 'share' })}>
      {dashboard.is_shared ? 'Sharing' : 'Share'}
      {dashboard.is_shared && <Badge tone="success">On</Badge>}
    </Button>
  )
  const actions = full ? (
    <Button icon={<Minimize size={14} aria-hidden />} onClick={() => set({ full: undefined })}>
      Exit full screen
    </Button>
  ) : (
    <>
      {!isEmpty && <SubscriptionButton kind="dashboard" id={dashboard.id} name={name} />}
      {layout.isSaving && (
        <span role="status" className="text-xs text-muted">
          Saving…
        </span>
      )}
      {layout.canUndo && (
        <Button icon={<Undo2 size={14} aria-hidden />} onClick={layout.undo}>
          Undo
        </Button>
      )}
      <KeysHelp />
      {share}
      {!isEmpty && (
        <CustomizeMenu customization={customization} hasGroups={Object.keys(groups).length > 0} onChange={(next) => save(next)} />
      )}
      {!isEmpty && (
        <Menu
          align="end"
          trigger={
            <Button variant="primary" icon={<Plus size={14} aria-hidden />}>
              Add
            </Button>
          }
        >
          {newTiles(null)}
          <MenuSeparator />
          <MenuItem icon={<Rows3 size={14} aria-hidden />} onSelect={() => setOpen({ what: 'new group', tile: null })}>
            Group
          </MenuItem>
        </Menu>
      )}
    </>
  )

  const openTile = open !== null && 'tile' in open && open.tile !== null ? byId.get(open.tile) : undefined
  const groupKey = open !== null && 'group' in open && open.group !== null ? { group_key: open.group } : {}
  const pending = { pending: change.isPending, error: change.error, onClose: close }
  const asked = { filters: overrides.filters, onChange: overrides.setFilters }
  const pickerOpen = (what: 'dates' | 'filters') => ({ open: picker === what, onOpenChange: (next: boolean) => setPicker(next ? what : null) })
  const sentNote = sent && (
    <Banner tone="success">
      <div className="flex items-center gap-2">
        <span className="min-w-0 flex-1">
          {sent.text}{' '}
          <Link to="/project/$teamId/dashboard/$dashboardId" params={{ teamId, dashboardId: sent.id }} className="font-medium underline">
            {sent.name || 'Untitled'}
          </Link>
        </span>
        <IconButton size="sm" label="Close this message" icon={<X size={14} aria-hidden />} onClick={() => setSent(null)} />
      </div>
    </Banner>
  )
  const canZoom = ({ filters_overrides: own }: Tile) => !own?.ignoreDashboardFilters && !own?.date_from && !own?.date_to

  return (
    <div className={cx(full && 'fixed inset-0 z-20 overflow-y-auto bg-page p-4')}>
      <SceneHeader
        name={dashboard.name}
        canEdit={!full}
        onRename={async (next) => {
          await change.mutateAsync({ name: next })
          toast.undo('The name was changed', undoChange({ name: dashboard.name }))
        }}
        description={dashboard.description}
        onDescribe={async (next) => {
          await change.mutateAsync({ description: next })
          toast.undo('The description was changed', undoChange({ description: dashboard.description }))
        }}
        icon={<LayoutDashboard size={18} aria-hidden />}
        {...(!full && {
          back: (
            <BackLink to="/project/$teamId/dashboard" memoryKey="dashboards">
              Dashboards
            </BackLink>
          ),
          suffix: <StarButton type="dashboard" ref={String(dashboard.id)} name={name} href={`dashboard/${dashboard.id}`} />,
        })}
        actions={actions}
      />
      {!full && (
        <DashboardPanel dashboard={dashboard} isExporting={exporting !== null} onTags={(tags) => change.mutateAsync({ tags })} onAction={panelAction} />
      )}
      {!isEmpty && (
        <div className="z-10 -mx-1 mb-3 flex flex-col gap-2 bg-page px-1 py-2 md:sticky md:top-12">
          <div className="flex flex-wrap items-start justify-between gap-2">
            <div role="group" aria-label="Filters of the dashboard" className="flex flex-wrap items-center gap-2">
              <DashboardDates {...asked} {...pickerOpen('dates')} />
              <IntervalPicker {...asked} />
              <FiltersPicker {...asked} {...pickerOpen('filters')} />
              <DashboardBreakdown {...asked} />
              <QuickFilterBar filters={quickFilters ?? []} choices={choices} onChange={(next) => set({ quick_filters: writeChoices(next) }, true)} />
              <AdvancedFilters {...asked} onColors={full ? undefined : () => setOpen({ what: 'colors' })} />
              {!full && (
                <UnsavedFilters
                  changes={changes}
                  onPreview={waitsForClick && !same(held, { filters, variables }) ? () => setHeld({ filters, variables }) : undefined}
                  onDiscard={() => {
                    overrides.reset()
                    setHeld({ filters: completeFilters(dashboard.filters), variables: dashboard.variables })
                  }}
                  onSave={() =>
                    save({ filters, variables }, () => {
                      set({ filters: undefined, variables: undefined })
                      setHeld({ filters, variables })
                    })
                  }
                  saving={change.isPending}
                />
              )}
            </div>
            <RefreshControl refresh={refresh} minutes={auto.minutes} onMinutes={auto.choose} />
          </div>
          <VariablesBar tiles={tiles} values={variables} onChange={overrides.setVariables} />
          {result && (
            <div role="group" aria-label="Filtered by a result" className="flex items-center gap-2 rounded-md bg-accent-soft px-3 py-1.5">
              <ListFilter size={14} className="shrink-0 text-accent" aria-hidden />
              <span className="min-w-0 truncate">
                Filtered by <strong>{result.title}</strong>
              </span>
              <IconButton size="sm" label="Remove this filter" icon={<X size={14} aria-hidden />} onClick={() => set({ result: undefined }, true)} />
            </div>
          )}
          {sentNote}
        </div>
      )}

      {isEmpty && sentNote}
      {isEmpty ? (
        <EmptyState
          title="Every great dashboard starts with one tile"
          action={
            <span className="flex flex-wrap justify-center gap-2">
              <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setOpen(NEW_TILES.insight)}>
                Add a chart
              </Button>
              <Menu trigger={<Button>Something else</Button>}>{newTiles(null)}</Menu>
            </span>
          }
        >
          Put charts, texts and lists next to each other here.
        </EmptyState>
      ) : (
        <WithTheme id={dashboard.data_color_theme_id} decides>
          <DashboardColors value={dashboard.breakdown_colors ?? NO_COLORS}>
            <LoadsAll value={exporting !== null}>
              {exporting !== null && (
                <p role="status" className="mb-2 text-muted">
                  Making the {exporting === 'png' ? 'picture' : 'PDF'}. All tiles load first.
                </p>
              )}
              <div ref={sheet}>
                <GroupedGrid
                  bands={bands}
                  customization={customization}
                  editing={editing}
                  onChange={layout.move}
                  onGroup={full ? undefined : changeGroup}
                  addMenu={full ? undefined : newTiles}
                  tab={search.tab}
                  onTab={(tab) => set({ tab })}
                >
                  {(id) => {
                    const tile = byId.get(id)
                    if (!tile) return null
                    const { insight } = tile
                    const spec = specs.get(id)
                    const menu = (tools?: TileTools) => {
                      const { query: _, ...own } = spec ?? { query: null }
                      return (
                        <TileMenu
                          tile={tile}
                          dashboardId={dashboard.id}
                          customization={customization}
                          search={{ dashboard: { ...own, id: dashboard.id } }}
                          tools={tools}
                          onAction={(action) => act(tile, action, tools)}
                        />
                      )
                    }
                    const isMarked = marked === id
                    if (insight && waits) return <TileFrame title={insightName(insight)} color={tile.color}>{() => <Skeleton className="m-3 h-24" />}</TileFrame>
                    return insight && spec ? (
                      <InsightTile
                        tile={{ ...tile, insight }}
                        spec={spec}
                        dashboard={{ id: dashboard.id, name }}
                        isStoredFor={isAsSaved}
                        actions={full ? undefined : menu}
                        movable={editing}
                        marked={isMarked}
                        onZoom={canZoom(tile) ? (dates) => overrides.setFilters({ ...overrides.filters, ...dates }) : undefined}
                        resultFilter={result?.tile === id ? result : undefined}
                        onResultFilter={(next) => set({ result: next ?? undefined }, true)}
                        onDescribe={(body) => changeInsight.mutateAsync({ insight, body })}
                      />
                    ) : (
                      <PlainTile tile={tile} teamId={teamId} actions={full ? undefined : menu()} movable={editing} marked={isMarked} />
                    )
                  }}
                </GroupedGrid>
              </div>
            </LoadsAll>
          </DashboardColors>
        </WithTheme>
      )}

      {open?.what === 'colors' && (
        <ColorsDialog open dashboard={dashboard} specs={specs} {...pending} onSave={(body) => save(body, close)} />
      )}
      {open?.what === 'quick filters' && (
        <QuickFiltersDialog open ids={dashboard.quick_filter_ids ?? []} {...pending} onSave={(quick_filter_ids) => save({ quick_filter_ids }, close)} />
      )}
      {open?.what === 'insight' && (
        <AddInsightDialog
          open
          onClose={close}
          dashboardId={dashboard.id}
          pending={change.isPending}
          present={new Set(tiles.flatMap(({ insight }) => (insight ? [insight.id] : [])))}
          onAdd={(insight) => saveTile({ insight: insight.id, ...groupKey }, () => toast.success(`${insightName(insight)} was added`))}
          onRemove={(insight) => {
            const tile = tiles.find((item) => item.insight?.id === insight.id)
            if (tile) removeTile(tile)
          }}
        />
      )}
      {open?.what === 'text' && (
        <TextDialog
          key={open.tile ?? 'new'}
          isNew={open.tile === null}
          body={openTile?.text?.body ?? ''}
          transparent={openTile?.transparent_background === true}
          {...pending}
          onSave={(body, transparent_background) => saveTile({ ...(openTile ? { id: openTile.id } : groupKey), text: { body }, transparent_background }, close)}
        />
      )}
      {open?.what === 'image' && (
        <ImageDialog
          key={open.tile ?? 'new'}
          picture={openTile?.text ? readPicture(openTile.text.body) : null}
          transparent={openTile?.transparent_background === true}
          {...pending}
          onSave={(body, transparent_background) => saveTile({ ...(openTile ? { id: openTile.id } : groupKey), text: { body }, transparent_background }, close)}
        />
      )}
      {open?.what === 'button' && (
        <ButtonDialog
          key={open.tile ?? 'new'}
          open
          button={openTile?.button_tile ?? null}
          {...pending}
          onSave={(button_tile) => saveTile({ ...(openTile ? { id: openTile.id } : groupKey), button_tile }, close)}
        />
      )}
      <Suspense fallback={null}>
        {open?.what === 'widgets' && (
          <AddWidgetsDialog {...pending} onSave={(widgets) => save({ tiles: widgets.map((widget) => ({ widget, ...groupKey })) }, close)} />
        )}
        {open?.what === 'widget' && openTile?.widget && (
          <WidgetDialog key={openTile.id} open widget={openTile.widget} {...pending} onSave={(widget) => saveTile({ id: openTile.id, widget }, close)} />
        )}
        {open?.what === 'alerts' && openTile?.insight && <ManageAlerts insightId={openTile.insight.id} onClose={close} />}
        {open?.what === 'subscriptions' && <ManageSubscriptions kind="dashboard" id={dashboard.id} name={name} start={open.start} onClose={close} />}
      </Suspense>
      {open?.what === 'rename' && openTile?.insight && (
        <RenameTileDialog
          insight={openTile.insight}
          pending={changeInsight.isPending}
          error={changeInsight.error}
          onSave={(body) => changeInsight.mutate({ insight: openTile.insight!, body }, { onSuccess: close })}
          onClose={close}
        />
      )}
      {open?.what === 'display' && openTile?.insight && (
        <DisplayDialog
          insight={openTile.insight}
          pending={changeInsight.isPending}
          error={changeInsight.error}
          onChange={(next: QueryNode) => changeInsight.mutate({ insight: openTile.insight!, body: { query: next } })}
          onClose={close}
        />
      )}
      {open?.what === 'override' && openTile && (
        <OverrideDialog key={openTile.id} tile={openTile} {...pending} onSave={(filters_overrides) => saveTile({ id: openTile.id, filters_overrides }, close)} />
      )}
      {open?.what === 'delete insight' && openTile?.insight && (
        <DeleteInsightDialog
          insight={openTile.insight}
          dashboardId={dashboard.id}
          pending={deleteInsight.isPending}
          error={deleteInsight.error}
          onConfirm={() => deleteInsight.mutate(openTile.insight!)}
          onClose={close}
        />
      )}
      {(open?.what === 'new group' || open?.what === 'rename group') && (
        <GroupDialog
          open
          title={open.what === 'rename group' ? groupOf(customization, open.group).title : null}
          {...pending}
          onSave={(title) => {
            const key = open.what === 'rename group' ? open.group : newKey()
            save(
              {
                groups: { ...groups, [key]: { ...groups[key], title } },
                ...(open.what === 'new group' && open.tile !== null && { tiles: [{ id: open.tile, group_key: key }] }),
              },
              close,
            )
          }}
        />
      )}
      {(open?.what === 'pick' || open?.what === 'copy group') && (
        <PickDashboardDialog
          open
          onClose={close}
          without={dashboard.id}
          title={open.what === 'copy group' ? 'Copy group to another dashboard' : open.keep ? 'Copy to another dashboard' : 'Move to another dashboard'}
          action={open.what === 'copy group' || open.keep ? 'Copy' : 'Move'}
          pending={send.isPending || copyGroup.isPending}
          error={send.error ?? copyGroup.error}
          onPick={(to) => (open.what === 'copy group' ? copyGroup.mutate({ group: open.group, to }) : send.mutate({ tile: open.tile, to, keep: open.keep }))}
        />
      )}
      {open?.what === 'duplicate' && <DuplicateDialog open onClose={close} dashboard={dashboard} />}
      {open?.what === 'project' && <CopyToProjectDialog dashboard={dashboard} onClose={close} />}
      {open?.what === 'template' && <SaveTemplateDialog dashboard={dashboard} onClose={close} />}
      <SharingDialog
        open={open?.what === 'share'}
        onClose={() => {
          close()
          void client.invalidateQueries({ queryKey: query.queryKey })
        }}
        of={{ kind: 'dashboards', id: dashboard.id }}
        name={dashboard.name || 'dashboard'}
      />
      <DeleteDialog open={open?.what === 'delete'} onClose={close} dashboards={[dashboard]} pending={remove.isPending} error={remove.error} onConfirm={remove.mutate} />
    </div>
  )
}

const newKey = () => `group-${Date.now().toString(36)}`

/** Fills the screen, where the browser allows it, and leaves again with Escape. */
function useFullScreen(full: boolean, onLeave: () => void) {
  useEffect(() => {
    if (!full) return
    // Not allowed without a click, such as after a reload. The page still fills the window.
    void document.documentElement.requestFullscreen?.().catch(() => undefined)
    return () => {
      if (document.fullscreenElement) void document.exitFullscreen().catch(() => undefined)
    }
  }, [full])
  useEffect(() => {
    if (!full) return
    const onChange = () => {
      if (!document.fullscreenElement) onLeave()
    }
    document.addEventListener('fullscreenchange', onChange)
    return () => document.removeEventListener('fullscreenchange', onChange)
  })
}
