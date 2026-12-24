import { Copy, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { BulkBar } from './bulk-bar'
import { Button } from './button'
import { FilterBar } from './filter-bar'
import { Panel } from './page'
import type { PropertyFilter } from './property-filter/filter'
import { SceneHeader } from './scene'
import { DataTable } from './table'
import type { TaxonomicGroup } from './taxonomic-picker'
import { toast } from './toast'

interface Report {
  id: number
  name: string
  views: number
}
const REPORTS: Report[] = ['Orders', 'Sign-ups', 'Visits', 'Refunds'].map((name, id) => ({ id, name, views: (id * 37) % 90 }))
const GROUPS: TaxonomicGroup[] = ['event_properties', 'person_properties', 'cohorts', 'sql']
const FILTERS: PropertyFilter[] = [
  { type: 'event', key: '$browser', operator: 'exact', value: ['Chrome', 'Firefox'] },
  { type: 'cohort', key: 'id', value: 11, operator: 'in', cohort_name: 'Paying customers' },
]
const save = () => Promise.resolve()

export default function Example() {
  const [selected, setSelected] = useState(new Set(['1', '2']))
  const [filters, setFilters] = useState(FILTERS)
  const [match, setMatch] = useState<'AND' | 'OR'>('AND')
  return (
    <>
      <div>
        <SceneHeader
          name="Reports of the shop"
          onRename={save}
          description="What the shop sold, and who came to see it."
          onDescribe={save}
          actions={
            <>
              <Button disabledReason="Only editors can share it">Share</Button>
              <Button variant="primary">New report</Button>
            </>
          }
        />
        <FilterBar teamId={1} groups={GROUPS} filters={filters} onChange={setFilters} match={match} onMatch={setMatch} />
      </div>
      <BulkBar count={selected.size} onClear={() => setSelected(new Set())}>
        <Button size="sm" variant="danger" onClick={() => toast.undo('Reports deleted', save)}>
          Delete
        </Button>
      </BulkBar>
      <Panel title="Reports" flush>
        <DataTable
          label="Reports"
          columns={[
            { id: 'name', header: 'Name', cell: (row) => <span className="font-medium">{row.name}</span>, sortValue: (row) => row.name },
            { id: 'views', header: 'Views', align: 'right', cell: (row) => row.views, sortValue: (row) => row.views },
          ]}
          rows={REPORTS}
          rowKey={(row) => row.id}
          selection={{ selected, onChange: setSelected }}
          expand={(row) => <p className="px-4 py-3 text-muted">More about {row.name}.</p>}
          rowMenu={(row) => [
            { label: 'Duplicate', icon: <Copy size={14} aria-hidden />, onSelect: () => toast.success(`${row.name} was copied`) },
            { label: 'Delete', icon: <Trash2 size={14} aria-hidden />, danger: true, separator: true, disabledReason: row.id === 0 ? 'It is in use' : undefined },
          ]}
          columnChoice={{ key: 'gallery-reports' }}
        />
      </Panel>
    </>
  )
}
