import { useQuery } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { ChevronsDownUp, ChevronsUpDown, Download } from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'

import { explainQueryError } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { saveXlsx } from '@/charts/core/save-rows'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { DateRangePicker } from '@/components/date-range-picker'
import { Input } from '@/components/field'
import { Menu, MenuItems } from '@/components/menu'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { toast } from '@/components/toast'
import { displayName } from '@/features/auth/api'
import { type Activity, type ActivityFilters, organizationActivityPath, projectActivityPath } from '@/features/discussion/api'
import { ActivityList, useActivity } from '@/features/discussion/history'
import { ACTIVITY_OPTIONS, KIND_OPTIONS } from '@/features/discussion/sentences'
import { download } from '@/lib/download'

import { type ActivitySearch, countMore, hasFilters, listIn, toFilters, toList } from './activity-search'
import { fetchActivityRows, membersQuery } from './api'
import { Segmented } from './segmented'
import { Setting, SettingsPage } from './setting'

const route = getRouteApi('/signed-in/project/$teamId/settings/activity')

/** The address of the file with all entries that fit. */
function exportOf(path: string, filters: ActivityFilters): string {
  const query = new URLSearchParams()
  for (const [key, value] of Object.entries(filters)) {
    if (value !== undefined) query.set(key, String(value))
  }
  return `${path}export/?${query}`
}

export function ActivityPage() {
  const { organization, project, team, isAdmin } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  // Only administrators may see what happens outside of the project.
  const isOrganization = isAdmin && search.view === 'organization'
  const path = isOrganization ? organizationActivityPath(organization.id) : projectActivityPath(project.id)
  const teamsOf = (id: string) => organization.projects.find((one) => String(one.id) === id)?.environments.map((one) => one.id) ?? []
  const filters = toFilters({ ...search, view: isOrganization ? 'organization' : undefined }, team.timezone, teamsOf)
  const pages = useActivity(path, filters)
  const change = (part: Partial<ActivitySearch>) => void navigate({ search: (before) => ({ ...before, ...part }), replace: true })
  const clear = () => void navigate({ search: { view: search.view }, replace: true })

  const [isSaving, setSaving] = useState(false)
  const saveExcel = async () => {
    setSaving(true)
    try {
      const [titles = [], ...rows] = await fetchActivityRows(exportOf(path, filters))
      saveXlsx('Activity logs', titles, rows)
    } catch (error) {
      toast.error('Could not export', explainQueryError(error as Error).detail)
    }
    setSaving(false)
  }

  const placeOf = ({ team_id, scope, item_id }: Activity) => {
    const id = scope === 'Project' ? Number(item_id) : organization.teams.find((one) => one.id === team_id)?.project_id
    return organization.projects.find((one) => one.id === id)?.name
  }
  const isFiltered = hasFilters(search)
  return (
    <SettingsPage title="Activity logs">
      <Setting
        id="activity-log-settings"
        description={
          isOrganization
            ? `Who changed what in ${organization.name}, with all its projects, people and keys. Entries are kept for a year.`
            : `Who changed what in ${project.name}. Entries are kept for a year.`
        }
      >
        <div className="flex flex-col gap-4">
          {isAdmin && (
            <Segmented
              label="Activity of"
              options={[
                { value: 'project', label: 'Project' },
                { value: 'organization', label: 'Organisation' },
              ]}
              value={isOrganization ? 'organization' : 'project'}
              onChange={(view) => change({ view: view === 'organization' ? view : undefined, projects: undefined })}
            />
          )}
          <div className="rounded-md border border-line bg-surface p-4">
            <div className="flex justify-end gap-2">
              <Menu
                align="end"
                trigger={
                  <Button size="sm" loading={isSaving} icon={<Download size={14} aria-hidden />}>
                    Export
                  </Button>
                }
              >
                <MenuItems
                  items={[
                    { label: 'CSV', onSelect: () => download(exportOf(path, filters)) },
                    { label: 'XLSX', onSelect: () => void saveExcel() },
                  ]}
                />
              </Menu>
              <Button size="sm" onClick={clear} disabledReason={isFiltered ? undefined : 'No active filters'}>
                Clear all
              </Button>
            </div>
            <Filters search={search} onChange={change} isOrganization={isOrganization} />
          </div>
          <ActivityList
            // Another filter starts at the top, with all entries closed.
            key={JSON.stringify([path, filters])}
            pages={pages}
            {...(isOrganization && { placeOf })}
            empty={
              isFiltered ? (
                <EmptyState title="No activity fits your filters" action={<Button onClick={clear}>Clear all</Button>}>
                  Try other filters or a longer time.
                </EmptyState>
              ) : (
                <EmptyState title="Nothing yet">After somebody changes something, you see it here.</EmptyState>
              )
            }
          />
        </div>
      </Setting>
    </SettingsPage>
  )
}

function Labelled({ label, children, about }: { label: string; children: ReactNode; about?: string }) {
  return (
    <div className="flex w-52 min-w-0 flex-col gap-1">
      <span className="font-medium">{label}</span>
      {children}
      {about !== undefined && <span className="text-xs text-muted">{about}</span>}
    </div>
  )
}

interface FiltersProps {
  search: ActivitySearch
  onChange: (part: Partial<ActivitySearch>) => void
  isOrganization: boolean
}

function Filters({ search, onChange, isOrganization }: FiltersProps) {
  const { organization } = useCurrentProject()
  const members = useQuery(membersQuery(organization.id))
  const more = countMore(search)
  const [open, setOpen] = useState(more > 0)
  return (
    <>
      <div className="flex flex-wrap items-start gap-4 pt-2">
        <div className="flex flex-col gap-1">
          <span className="font-medium">Date range</span>
          <DateRangePicker
            value={{ date_from: search.from ?? null, date_to: search.to ?? null }}
            onChange={({ date_from, date_to }) => onChange({ from: date_from ?? undefined, to: date_to ?? undefined })}
            placeholder="All time"
          />
        </div>
        {isOrganization && (
          <Labelled label="Project">
            <MultiCombobox
              aria-label="Project"
              placeholder="All projects"
              options={organization.projects.map(({ id, name }) => ({ value: String(id), label: name })).toSorted((a, b) => a.label.localeCompare(b.label))}
              values={listIn(search.projects)}
              onChange={(projects) => onChange({ projects: toList(projects) })}
            />
          </Labelled>
        )}
        <Labelled label="User">
          <MultiCombobox
            aria-label="User"
            placeholder="All users"
            loading={members.isPending}
            options={(members.data ?? []).map(({ user }) => ({ value: user.uuid, label: displayName(user), description: user.email }))}
            values={listIn(search.user)}
            onChange={(user) => onChange({ user: toList(user) })}
          />
        </Labelled>
        <Labelled label="Scope">
          <MultiCombobox
            aria-label="Scope"
            placeholder="All scopes"
            options={KIND_OPTIONS}
            values={listIn(search.scope)}
            onChange={(scope) => onChange({ scope: toList(scope) })}
          />
        </Labelled>
        <Labelled label="Activity">
          <MultiCombobox
            aria-label="Activity"
            placeholder="All activities"
            options={ACTIVITY_OPTIONS}
            values={listIn(search.activity)}
            onChange={(activity) => onChange({ activity: toList(activity) })}
          />
        </Labelled>
        <div className="flex items-center gap-1 self-end">
          <Button
            variant="ghost"
            size="sm"
            aria-expanded={open}
            icon={open ? <ChevronsDownUp size={14} aria-hidden /> : <ChevronsUpDown size={14} aria-hidden />}
            onClick={() => setOpen(!open)}
          >
            More filters
          </Button>
          {!open && more > 0 && <Badge tone="info">{more}</Badge>}
        </div>
      </div>
      {open && (
        <div className="mt-4 flex flex-wrap items-start gap-4 border-t border-line pt-4">
          <Labelled label="Is system activity?" about="What the server did by itself.">
            <Select
              aria-label="Is system activity?"
              options={[
                { value: 'all', label: 'All' },
                { value: 'true', label: 'Yes' },
                { value: 'false', label: 'No' },
              ]}
              value={search.system === undefined ? 'all' : search.system ? 'true' : 'false'}
              onChange={(next) => onChange({ system: next === 'all' ? undefined : next === 'true' })}
            />
          </Labelled>
          <Labelled label="Item IDs" about="Of a dashboard, a flag and so on.">
            <MultiCombobox
              aria-label="Item IDs"
              placeholder="Enter item IDs"
              allowCustom
              options={[]}
              values={listIn(search.items)}
              onChange={(items) => onChange({ items: toList(items) })}
            />
          </Labelled>
          <Labelled label="Field" about="Its name, such as timezone.">
            <Typed label="Field" value={search.field} onChange={(field) => onChange({ field })} />
          </Labelled>
          <Labelled label="Search" about="In names, fields and values.">
            <Typed label="Search" value={search.search} onChange={(text) => onChange({ search: text })} />
          </Labelled>
        </div>
      )}
    </>
  )
}

/** A box that asks the server a moment after the last key, and not at each one. */
function Typed({ label, value = '', onChange }: { label: string; value?: string | undefined; onChange: (value: string | undefined) => void }) {
  const [text, setText] = useState(value)
  const [known, setKnown] = useState(value)
  // "Clear all" and the Back button change it from outside.
  if (value !== known) {
    setKnown(value)
    setText(value)
  }
  useEffect(() => {
    if (text.trim() === value) return
    const timer = setTimeout(() => onChange(text.trim() || undefined), 400)
    return () => clearTimeout(timer)
    // A new `onChange` comes with each render and must not start the wait again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [text, value])
  return <Input type="search" aria-label={label} value={text} onValueChange={setText} />
}
