import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useParams, useSearch } from '@tanstack/react-router'
import {
  ChartLine,
  Copy,
  Ellipsis,
  House,
  LayoutTemplate,
  List,
  ListFilter,
  Maximize,
  Minimize,
  MousePointerClick,
  Move,
  Palette,
  Pencil,
  Pin,
  PinOff,
  Plus,
  RefreshCw,
  Rows3,
  Share2,
  Trash2,
  Type,
} from 'lucide-react'
import { Suspense, useEffect, useMemo, useState } from 'react'

import { useMutation } from '@/api/mutation'
import type { QuerySpec } from '@/api/query'
import { ApiError } from '@/api/request'
import { NotFound } from '@/app/root'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { PageHeader } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, LoadingState, Skeleton } from '@/components/states'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { MessagesMenu } from '@/features/alerts/messages-menu'
import { type BreakdownColor, DashboardColors } from '@/features/insights/breakdown-colors'
import { WithTheme } from '@/features/insights/themes'
import { cx } from '@/lib/cx'

import {
  type Box,
  copyTile,
  type Dashboard,
  type DashboardChange,
  type DashboardFilters,
  dashboardQuery,
  dashboardsKey,
  homeQuery,
  moveTile,
  saveTemplate,
  setHomeDashboard,
  type Tile,
  type TileChange,
  tileSpec,
  updateDashboard,
  type VariableValues,
} from './api'
import { ColorsDialog } from './colors-dialog'
import { AddInsightDialog, ButtonDialog, DeleteDialog, DetailsDialog, DuplicateDialog, GroupDialog, PickDashboardDialog, TextDialog, useRestore } from './dialogs'
import { completeFilters, DashboardBreakdown, DatesPicker, FiltersPicker, VariablesBar } from './filter-bar'
import { type GroupAction, GroupedGrid } from './grouped-grid'
import { type Band, bandsOf, groupOf, showsTabs, stack } from './groups'
import { InsightTile, useRefreshAll } from './insight-tile'
import { insightName } from './names'
import { QuickFilterBar, quickProperties, QuickFiltersDialog, readChoices, useQuickFilters, writeChoices } from './quick-filters'
import { placeTiles, type Placed } from './layout'
import { SharingDialog } from './sharing-dialog'
import { PlainTile } from './plain-tile'
import { TileFrame } from './tile'
import { TileMenu, type TileMenuAction } from './tile-menu'
import { WidgetDialog } from './widgets'

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)

export function DashboardPage() {
  const teamId = useTeamId()
  const { dashboardId } = useParams({ from: '/signed-in/project/$teamId/dashboard/$dashboardId' })
  const dashboard = useQuery(dashboardQuery(teamId, dashboardId))
  if (dashboard.data) return <DashboardView key={dashboardId} dashboard={dashboard.data} />
  if (dashboard.error instanceof ApiError && dashboard.error.status === 404) return <NotFound />
  if (dashboard.error) return <ErrorState isPage error={dashboard.error} onRetry={() => void dashboard.refetch()} />
  return <LoadingState label="Loading the dashboard…" />
}

const NO_COLORS: BreakdownColor[] = []

const REFRESH = [
  { value: '0', label: 'No auto refresh' },
  { value: '1', label: 'Every minute' },
  { value: '5', label: 'Every 5 minutes' },
  { value: '15', label: 'Every 15 minutes' },
  { value: '60', label: 'Every hour' },
]

type Open =
  | { what: 'insight' | 'share' | 'details' | 'duplicate' | 'delete' | 'colors' | 'quick filters' }
  | { what: 'text' | 'button' | 'widget'; tile: Tile | null }
  | { what: 'group'; tile: Tile }
  | { what: 'rename'; group: string }
  | { what: 'move' | 'copy' | 'remove'; tile: Tile }

/** Filters and variables: what the address says, or what is saved. */
function useOverrides(dashboard: Dashboard) {
  const search = useSearch({ from: '/signed-in/project/$teamId/dashboard/$dashboardId' })
  const navigate = useNavigate({ from: '/project/$teamId/dashboard/$dashboardId' })
  const set = (next: Partial<typeof search>) =>
    void navigate({ search: (before) => ({ ...before, ...next }), replace: true })
  const filters = search.filters ?? dashboard.filters
  const variables = search.variables ?? dashboard.variables
  return {
    ...search,
    filters,
    variables,
    isChanged: !same(completeFilters(filters), completeFilters(dashboard.filters)) || !same(variables, dashboard.variables),
    setFilters: (next: DashboardFilters) => set({ filters: next }),
    setVariables: (next: VariableValues) => set({ variables: next }),
    reset: () => set({ filters: undefined, variables: undefined }),
    set,
  }
}

export function DashboardView({ dashboard }: { dashboard: Dashboard }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const navigate = useNavigate()
  const overrides = useOverrides(dashboard)
  const [open, setOpen] = useState<Open | null>(null)
  /** Places that are not saved yet. `null` while nobody arranges the tiles. */
  const [places, setPlaces] = useState<Placed[] | null>(null)
  const { tiles } = dashboard
  const query = dashboardQuery(teamId, dashboard.id)

  const show = (next: Dashboard) => {
    // The answer to a change has no results, and what is shown stays as it is.
    const before = new Map(tiles.map((tile) => [tile.id, tile.insight]))
    const merged = next.tiles.map((tile) => ({
      ...tile,
      insight: tile.insight && { ...before.get(tile.id), ...tile.insight },
    }))
    client.setQueryData(query.queryKey, { ...next, tiles: merged })
    void client.invalidateQueries({ queryKey: [...dashboardsKey(teamId), 'list'] })
    void client.invalidateQueries({ queryKey: [...dashboardsKey(teamId), 'home'] })
  }
  const change = useMutation({
    mutationFn: (body: DashboardChange) => updateDashboard(teamId, dashboard.id, body),
    onSuccess: show,
  })
  const close = () => {
    setOpen(null)
    change.reset()
  }
  /** A dialog that is open shows the error itself. */
  const save = (body: DashboardChange, onSuccess?: () => void) =>
    change.mutate(body, {
      onSuccess: () => onSuccess?.(),
      onError: (error) => {
        if (open === null || open.what === 'insight') toast.error('This could not be saved', error.message)
      },
    })
  const saveTile = (tile: TileChange, onSuccess?: () => void) => save({ tiles: [tile] }, onSuccess)
  const restore = useRestore()
  const remove = useMutation({
    mutationFn: (withInsights: boolean) =>
      updateDashboard(teamId, dashboard.id, { deleted: true, ...(withInsights && { delete_insights: true }) }),
    onSuccess: async () => {
      await navigate({ to: '/project/$teamId/dashboard', params: { teamId }, search: { search: undefined } })
      await client.invalidateQueries({ queryKey: dashboardsKey(teamId) })
      toast.undoable('Dashboard deleted', () => restore.mutate([dashboard.id]))
    },
  })
  const send = useMutation({
    mutationFn: ({ tile, to, keep }: { tile: number; to: number; keep: boolean }) =>
      (keep ? copyTile : moveTile)(teamId, dashboard.id, tile, to),
    onSuccess: async (_, { keep }) => {
      close()
      await client.invalidateQueries({ queryKey: dashboardsKey(teamId) })
      toast.success(keep ? 'Tile copied' : 'Tile moved')
    },
  })
  const makeHome = useMutation({
    mutationFn: () => setHomeDashboard(teamId, dashboard.id),
    onSuccess: (home) => {
      client.setQueryData(homeQuery(teamId).queryKey, home)
      toast.success('This dashboard is now on the home page')
    },
    onError: (error) => toast.error('This could not be saved', error.message),
  })
  const template = useMutation({
    mutationFn: () => saveTemplate(teamId, dashboard, dashboard.name),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ['dashboard-templates', teamId] })
      toast.success('Saved as a template', 'You find it under New dashboard.')
    },
    onError: (error) => toast.error('This could not be saved', error.message),
  })

  const filters = completeFilters(overrides.filters)
  const quickFilters = useQuickFilters(dashboard.quick_filter_ids)
  const choices = readChoices(overrides.quick_filters)
  const quick = quickProperties(quickFilters ?? [], choices)
  // What is picked at the top is on top of the filters, and is not saved with them.
  const shownFilters = quick.length > 0 ? { ...filters, properties: [...(filters.properties ?? []), ...quick] } : filters
  // Numbers without a filter that is in the address would be wrong, so the tiles wait for it.
  const waits = quickFilters === undefined && Object.keys(choices).length > 0
  const filtersKey = JSON.stringify([shownFilters, overrides.variables])
  const specs = useMemo(() => {
    const [now, variables] = JSON.parse(filtersKey) as [DashboardFilters, VariableValues]
    return new Map(tiles.map((tile) => [tile.id, waits ? null : tileSpec(tile, now, variables)]))
  }, [tiles, filtersKey, waits])
  const { refreshAll, isRefreshing } = useRefreshAll(
    teamId,
    [...specs.values()].filter((spec): spec is QuerySpec => spec !== null),
    overrides.refresh,
  )

  const { customization } = dashboard
  const tabs = showsTabs(customization)
  // Groups take the whole width, so the places are those that people see.
  const placed = useMemo(() => stack(bandsOf(placeTiles(tiles), tiles, tabs)), [tiles, tabs])
  const shown = places ? [...places, ...placed.filter(({ id }) => !places.some((place) => place.id === id))] : placed
  const present = shown.filter(({ id }) => tiles.some((tile) => tile.id === id))
  const bands = bandsOf(present, tiles, tabs)
  const boxOf = ({ x, y, w, h }: Box): Box => ({ x, y, w, h })
  const isMoved = places !== null && present.some((place) => !same(boxOf(place), boxOf(placed.find(({ id }) => id === place.id) ?? place)))
  const byId = new Map(tiles.map((tile) => [tile.id, tile]))
  // One group that gets larger moves those below it, which may have been stored in another way.
  const moved = isMoved ? present.filter(({ id, ...place }) => !same(boxOf(place), byId.get(id)?.layouts.sm)) : []
  const arranging = places !== null
  const finish = () => {
    if (moved.length === 0) return setPlaces(null)
    const changes = moved.map(({ id, ...place }) => ({ id, layouts: { ...byId.get(id)?.layouts, sm: boxOf(place) } }))
    save({ tiles: changes }, () => setPlaces(null))
  }

  const full = overrides.full === true
  useFullScreen(full, () => overrides.set({ full: undefined }))

  const act = (tile: Tile, action: TileMenuAction) => {
    if (action.do === 'edit') return setOpen({ what: tile.button_tile ? 'button' : tile.widget ? 'widget' : 'text', tile })
    if (action.do === 'change') return saveTile({ id: tile.id, ...action.change })
    if (action.do === 'place') {
      // Only among those that stand together: the others are in another group.
      const change = (band: Band) => (band.places.some(({ id }) => id === tile.id) ? { ...band, places: action.places(band.places) } : band)
      return setPlaces(stack(bands.map(change)))
    }
    setOpen({ what: action.do, tile })
  }

  const groups = customization?.groups ?? {}
  const changeGroup = (key: string, action: GroupAction) => {
    if (action.do === 'rename') return setOpen({ what: 'rename', group: key })
    if (action.do === 'change') return save({ groups: { ...groups, [key]: { ...groups[key], ...action.change } } })
    const { [key]: _, ...others } = groups
    save({ groups: others, tiles: tiles.filter(({ group_key }) => group_key === key).map(({ id }) => ({ id, group_key: null })) })
  }
  /** For the tile that is added with a dialog, and those that are changed with it. */
  const openTile = open !== null && 'tile' in open ? open.tile : null

  const actions = (
    <>
      <Select
        inline
        aria-label="Auto refresh"
        options={REFRESH}
        value={REFRESH.some(({ value }) => value === String(overrides.refresh)) ? String(overrides.refresh) : '0'}
        onChange={(value) => overrides.set({ refresh: value === '0' ? undefined : Number(value) })}
      />
      <Button icon={<RefreshCw size={14} aria-hidden />} loading={isRefreshing} onClick={refreshAll}>
        Refresh all
      </Button>
      <IconButton
        label={full ? 'Leave full screen' : 'Full screen'}
        icon={full ? <Minimize size={16} aria-hidden /> : <Maximize size={16} aria-hidden />}
        onClick={() => overrides.set({ full: full ? undefined : true })}
      />
      {!full && (
        <>
          <MessagesMenu kind="dashboard" source={{ id: dashboard.id, name: dashboard.name, query: null }} />
          <Menu
            align="end"
            trigger={<IconButton label="More" icon={<Ellipsis size={16} aria-hidden />} />}
          >
            <MenuItem icon={<Pencil size={14} aria-hidden />} onSelect={() => setOpen({ what: 'details' })}>
              Name, description and tags
            </MenuItem>
            <MenuItem
              icon={dashboard.pinned ? <PinOff size={14} aria-hidden /> : <Pin size={14} aria-hidden />}
              onSelect={() => save({ pinned: !dashboard.pinned })}
            >
              {dashboard.pinned ? 'Unpin' : 'Pin'}
            </MenuItem>
            <MenuItem icon={<House size={14} aria-hidden />} onSelect={() => makeHome.mutate()}>
              Show on the home page
            </MenuItem>
            <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={() => setOpen({ what: 'duplicate' })}>
              Duplicate
            </MenuItem>
            {bands.some(({ group }) => group !== null) && (
              <MenuItem icon={<Rows3 size={14} aria-hidden />} onSelect={() => save({ group_display: tabs ? 'sections' : 'tabs' })}>
                {tabs ? 'Show groups below each other' : 'Show groups as tabs'}
              </MenuItem>
            )}
            <MenuItem icon={<Palette size={14} aria-hidden />} onSelect={() => setOpen({ what: 'colors' })}>
              Colours
            </MenuItem>
            <MenuItem icon={<ListFilter size={14} aria-hidden />} onSelect={() => setOpen({ what: 'quick filters' })}>
              Quick filters
            </MenuItem>
            <MenuItem icon={<LayoutTemplate size={14} aria-hidden />} onSelect={() => template.mutate()}>
              Save as a template
            </MenuItem>
            <MenuSeparator />
            <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => setOpen({ what: 'delete' })}>
              Delete
            </MenuItem>
          </Menu>
          <Button icon={<Share2 size={14} aria-hidden />} onClick={() => setOpen({ what: 'share' })}>
            Share
          </Button>
          {arranging ? (
            <>
              <Button onClick={() => setPlaces(null)}>Cancel</Button>
              <Button variant="primary" loading={change.isPending} onClick={finish}>
                Save layout
              </Button>
            </>
          ) : (
            <>
              <Button icon={<Move size={14} aria-hidden />} disabled={tiles.length === 0} onClick={() => setPlaces(placed)}>
                Arrange
              </Button>
              <Menu
                align="end"
                trigger={
                  <Button variant="primary" icon={<Plus size={14} aria-hidden />}>
                    Add
                  </Button>
                }
              >
                <MenuItem icon={<ChartLine size={14} aria-hidden />} onSelect={() => setOpen({ what: 'insight' })}>
                  Insight
                </MenuItem>
                <MenuItem icon={<Type size={14} aria-hidden />} onSelect={() => setOpen({ what: 'text', tile: null })}>
                  Text
                </MenuItem>
                <MenuItem icon={<List size={14} aria-hidden />} onSelect={() => setOpen({ what: 'widget', tile: null })}>
                  List of recordings, errors and more
                </MenuItem>
                <MenuItem icon={<MousePointerClick size={14} aria-hidden />} onSelect={() => setOpen({ what: 'button', tile: null })}>
                  Button
                </MenuItem>
              </Menu>
            </>
          )}
        </>
      )}
    </>
  )

  return (
    <div className={cx(full && 'fixed inset-0 z-20 overflow-y-auto bg-page p-4')}>
      <UnsavedGuard when={moved.length > 0} />
      <PageHeader
        title={dashboard.name || 'Untitled'}
        description={dashboard.description}
        actions={actions}
        back={
          !full && (
            <Link to="/project/$teamId/dashboard" params={{ teamId }} search={{ search: undefined }} className="hover:underline">
              Dashboards
            </Link>
          )
        }
      />
      <div className="mb-4 flex flex-col gap-3">
        <div className="flex flex-wrap items-center gap-2">
          <DatesPicker filters={overrides.filters} onChange={overrides.setFilters} />
          <FiltersPicker filters={overrides.filters} onChange={overrides.setFilters} />
          <DashboardBreakdown filters={overrides.filters} onChange={overrides.setFilters} />
          <QuickFilterBar filters={quickFilters ?? []} choices={choices} onChange={(next) => overrides.set({ quick_filters: writeChoices(next) })} />
          {dashboard.is_shared && <Badge tone="info">Shared with a link</Badge>}
          {dashboard.tags.map((tag) => (
            <Badge key={tag}>{tag}</Badge>
          ))}
        </div>
        <VariablesBar tiles={tiles} values={overrides.variables} onChange={overrides.setVariables} />
        {overrides.isChanged && !full && (
          <Banner>
            <div className="flex flex-wrap items-center gap-2">
              <span className="flex-1 basis-60">Only you see these filters. The address has them, so you can send it to others.</span>
              <Button size="sm" onClick={overrides.reset}>
                Reset
              </Button>
              <Button
                size="sm"
                loading={change.isPending}
                onClick={() => save({ filters, variables: overrides.variables }, overrides.reset)}
              >
                Save for everybody
              </Button>
            </div>
          </Banner>
        )}
      </div>

      {tiles.length === 0 ? (
        <EmptyState
          title="This dashboard is empty"
          action={<Button onClick={() => setOpen({ what: 'insight' })}>Add an insight</Button>}
        >
          Put insights and texts next to each other here.
        </EmptyState>
      ) : (
        <WithTheme id={dashboard.data_color_theme_id} decides>
          <DashboardColors value={dashboard.breakdown_colors ?? NO_COLORS}>
            <GroupedGrid
              bands={bands}
              customization={customization}
              editing={arranging}
              onChange={setPlaces}
              onGroup={arranging || full ? undefined : changeGroup}
            >
              {(id) => {
                const tile = byId.get(id)
                if (!tile) return null
                const menu = full ? undefined : <TileMenu tile={tile} customization={customization} arranging={arranging} onAction={(action) => act(tile, action)} />
                const spec = specs.get(id)
                const { insight } = tile
                if (insight && waits) return <TileFrame title={insightName(insight)} color={tile.color}>{() => <Skeleton className="m-3 h-24" />}</TileFrame>
                return insight && spec ? (
                  <InsightTile
                    tile={{ ...tile, insight }}
                    spec={spec}
                    dashboardId={dashboard.id}
                    isStoredFor={!overrides.isChanged && quick.length === 0}
                    actions={menu}
                    movable={arranging}
                  />
                ) : (
                  <PlainTile tile={tile} teamId={teamId} actions={menu} movable={arranging} />
                )
              }}
            </GroupedGrid>
          </DashboardColors>
        </WithTheme>
      )}

      {open?.what === 'colors' && (
        <ColorsDialog open onClose={close} dashboard={dashboard} specs={specs} pending={change.isPending} error={change.error} onSave={(body) => save(body, close)} />
      )}
      {open?.what === 'quick filters' && (
        <QuickFiltersDialog
          open
          onClose={close}
          ids={dashboard.quick_filter_ids ?? []}
          pending={change.isPending}
          error={change.error}
          onSave={(quick_filter_ids) => save({ quick_filter_ids }, close)}
        />
      )}
      <AddInsightDialog
        open={open?.what === 'insight'}
        onClose={close}
        pending={change.isPending}
        present={new Set(tiles.flatMap(({ insight }) => (insight ? [insight.id] : [])))}
        onAdd={(insight) => saveTile({ insight: insight.id }, () => toast.success('Insight added'))}
      />
      <TextDialog
        key={open?.what === 'text' ? `text ${open.tile?.id ?? 'new'}` : 'text'}
        open={open?.what === 'text'}
        onClose={close}
        isNew={open?.what === 'text' && open.tile === null}
        body={open?.what === 'text' ? (open.tile?.text?.body ?? '') : ''}
        pending={change.isPending}
        error={change.error}
        onSave={(body) => {
          const id = open?.what === 'text' ? open.tile?.id : undefined
          saveTile({ ...(id !== undefined && { id }), text: { body } }, close)
        }}
      />
      <ButtonDialog
        key={open?.what === 'button' ? `button ${openTile?.id ?? 'new'}` : 'button'}
        open={open?.what === 'button'}
        onClose={close}
        button={openTile?.button_tile ?? null}
        pending={change.isPending}
        error={change.error}
        onSave={(button_tile) => saveTile({ ...(openTile && { id: openTile.id }), button_tile }, close)}
      />
      {open?.what === 'widget' && (
        <Suspense fallback={null}>
          <WidgetDialog
            key={openTile?.id ?? 'new'}
            open
            onClose={close}
            widget={openTile?.widget ?? null}
            pending={change.isPending}
            error={change.error}
            onSave={(widget) => saveTile({ ...(openTile && { id: openTile.id }), widget }, close)}
          />
        </Suspense>
      )}
      <GroupDialog
        key={open?.what === 'group' || open?.what === 'rename' ? open.what : 'no group'}
        open={open?.what === 'group' || open?.what === 'rename'}
        onClose={close}
        title={open?.what === 'rename' ? groupOf(customization, open.group).title : null}
        pending={change.isPending}
        error={change.error}
        onSave={(title) => {
          const key = open?.what === 'rename' ? open.group : `group-${Date.now().toString(36)}`
          save(
            {
              groups: { ...groups, [key]: { ...groups[key], title } },
              ...(open?.what === 'group' && { tiles: [{ id: open.tile.id, group_key: key }] }),
            },
            close,
          )
        }}
      />
      <DetailsDialog
        open={open?.what === 'details'}
        onClose={close}
        dashboard={dashboard}
        pending={change.isPending}
        error={change.error}
        onSave={(body) => (Object.keys(body).length === 0 ? close() : save(body, close))}
      />
      <DuplicateDialog open={open?.what === 'duplicate'} onClose={close} dashboard={dashboard} />
      <SharingDialog
        open={open?.what === 'share'}
        onClose={() => {
          close()
          void client.invalidateQueries({ queryKey: query.queryKey })
        }}
        of={{ kind: 'dashboards', id: dashboard.id }}
        name={dashboard.name || 'dashboard'}
      />
      <PickDashboardDialog
        key={open?.what === 'move' || open?.what === 'copy' ? `${open.what} ${open.tile.id}` : 'pick'}
        open={open?.what === 'move' || open?.what === 'copy'}
        onClose={close}
        without={dashboard.id}
        title={open?.what === 'move' ? 'Move to another dashboard' : 'Copy to another dashboard'}
        action={open?.what === 'move' ? 'Move' : 'Copy'}
        pending={send.isPending}
        error={send.error}
        onPick={(to) => {
          if (open?.what === 'move' || open?.what === 'copy') send.mutate({ tile: open.tile.id, to, keep: open.what === 'copy' })
        }}
      />
      <ConfirmDialog
        open={open?.what === 'remove'}
        onOpenChange={(next) => !next && close()}
        title="Remove this tile?"
        confirmLabel="Remove"
        pending={change.isPending}
        error={change.error}
        onConfirm={() => open?.what === 'remove' && saveTile({ id: open.tile.id, deleted: true }, close)}
      >
        {open?.what === 'remove' && open.tile.insight
          ? 'The insight itself stays, and you can add it again.'
          : `The ${open?.what === 'remove' && open.tile.text ? 'text' : 'tile'} is lost.`}
      </ConfirmDialog>
      <DeleteDialog
        open={open?.what === 'delete'}
        onClose={close}
        dashboards={[dashboard]}
        pending={remove.isPending}
        error={remove.error}
        onConfirm={remove.mutate}
      />
    </div>
  )
}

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
