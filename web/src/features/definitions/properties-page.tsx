import { getRouteApi } from '@tanstack/react-router'
import { Tags } from 'lucide-react'
import { useEffect, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Input } from '@/components/field'
import { useGroupTypes } from '@/components/property-filter/api'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { useSettled } from '@/lib/use-settled'

import { type PropertyDefinition, usePropertyList } from './api'
import { DefinitionName, DefinitionPanel, typeLabel } from './definition-panel'
import { DefinitionsHeader } from './header'
import { type Owner, OWNERS } from './routes'

const route = getRouteApi('/signed-in/project/$teamId/data-management/properties')

export function PropertyDefinitionsPage() {
  const teamId = useTeamId()
  const { q: first, of } = route.useSearch()
  const navigate = route.useNavigate()
  const [text, setText] = useState(first ?? '')
  const q = useSettled(text.trim())
  useEffect(() => {
    void navigate({ search: (search) => ({ ...search, q: q || undefined }), replace: true })
  }, [navigate, q])
  const [open, setOpen] = useState<PropertyDefinition | null>(null)
  const types = useGroupTypes(teamId).data ?? []
  const isGroup = of !== undefined && /^\d$/.test(of)
  const properties = usePropertyList(teamId, q, isGroup ? 'group' : of === 'person' || of === 'session' ? of : 'event', isGroup ? Number(of) : null)
  // Those of sessions are made by the server, so there is nothing to change.
  const isFixed = of === 'session'
  const columns: Column<PropertyDefinition>[] = [
    {
      id: 'name',
      header: 'Property',
      cell: (item) =>
        isFixed ? <span className="font-medium">{item.name}</span> : <DefinitionName item={item} onOpen={() => setOpen(item)} />,
    },
    { id: 'type', header: 'Kind of value', belowOnPhone: true, cell: (item) => typeLabel(item.property_type) },
  ]
  const owners: { value: Owner | 'event'; label: string }[] = [
    { value: 'event', label: 'Of events' },
    { value: 'person', label: 'Of persons' },
    { value: 'session', label: 'Of sessions' },
    ...types.flatMap((type) => {
      const value = OWNERS.find((owner) => owner === String(type.group_type_index))
      return value ? [{ value, label: `Of ${type.name_plural ?? type.group_type}` }] : []
    }),
  ]
  return (
    <>
      <DefinitionsHeader />
      <div className="mb-3 flex flex-wrap gap-2">
        <div className="w-full sm:w-72">
          <Input type="search" aria-label="Search properties" placeholder="Search properties" value={text} onValueChange={setText} />
        </div>
        <Select
          inline
          aria-label="Whose properties"
          options={owners}
          value={of ?? 'event'}
          onChange={(next) => {
            setOpen(null)
            void navigate({ search: (search) => ({ ...search, of: next === 'event' ? undefined : next }), replace: true })
          }}
        />
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Properties"
          columns={columns}
          rows={properties.rows}
          rowKey={(item) => item.id}
          selectedKey={open?.id ?? null}
          error={properties.error}
          onRetry={properties.refetch}
          more={properties.more}
          empty={
            q ? (
              <EmptyState title="Nothing found" />
            ) : (
              <EmptyState icon={<Tags size={20} aria-hidden />} title="No properties yet">They are listed here after your app has sent them.</EmptyState>
            )
          }
        />
      </div>
      <DefinitionPanel kind="property_definitions" item={open} onClose={() => setOpen(null)} />
    </>
  )
}
