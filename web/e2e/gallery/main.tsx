import '@/styles.css'

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { Copy, Inbox, Pencil, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { createRoot } from 'react-dom/client'

import { TimeSeriesChart } from '@/charts'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { CodeBlock, CopyField } from '@/components/code-block'
import { CodeEditor } from '@/components/code-editor'
import { Combobox, MultiCombobox } from '@/components/combobox'
import { DateRangePicker } from '@/components/date-range-picker'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Menu, MenuChoice, MenuItem, MenuSeparator } from '@/components/menu'
import { PageHeader, Panel } from '@/components/page'
import { type PropertyFilter, PropertyFilterEditor } from '@/components/property-filter'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Checkbox, Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { toast, Toaster } from '@/components/toast'
import { TooltipProvider } from '@/components/tooltip'
import type { DateRange } from '@/lib/date-range'

import { Entry } from './entry'

interface Row {
  id: number
  event: string
  count: number
}
const ROWS: Row[] = Array.from({ length: 5000 }, (_, id) => ({ id, event: `event ${id}`, count: (id * 7919) % 5003 }))
const COLUMNS: Column<Row>[] = [
  { id: 'event', header: 'Event', width: '12rem', cell: (row) => row.event, sortValue: (row) => row.event },
  { id: 'count', header: 'Count', width: '8rem', cell: (row) => row.count, sortValue: (row) => row.count, align: 'right' },
]
const BROWSERS = ['Chrome', 'Edge', 'Firefox', 'Safari'].map((value) => ({ value, label: value }))

const CHART = [12, 19, 8, 15, 22, 17, 25]
const DAYS = CHART.map((_, day) => `2026-12-0${day + 1}`)

const FILTERS: PropertyFilter[] = [
  { type: 'event', key: '$browser', operator: 'exact', value: ['Chrome', 'Firefox'] },
  { type: 'person', key: 'seats', operator: 'between', value: [5, 50] },
  { type: 'event', key: 'ordered_at', operator: 'is_date_after', value: '-7d' },
  { type: 'group', key: 'industry', operator: 'is_set', group_type_index: 0 },
  { type: 'cohort', key: 'id', value: 11, operator: 'in', cohort_name: 'Paying customers' },
  { type: 'hogql', key: "properties.plan = 'team'" },
]

function Gallery() {
  const [range, setRange] = useState<DateRange>({ date_from: '-7d', date_to: null })
  const [filters, setFilters] = useState(FILTERS)
  const [query, setQuery] = useState("SELECT event, count()\nFROM events\nWHERE event = 'order placed' -- today\nLIMIT 10")
  const [ran, setRan] = useState(0)
  const [tab, setTab] = useState('one')
  const [zone, setZone] = useState('Chrome')
  const [browsers, setBrowsers] = useState(['Chrome'])
  const [size, setSize] = useState('a')
  const [dialog, setDialog] = useState<'form' | 'confirm' | null>(null)
  return (
    <main className="mx-auto flex max-w-5xl flex-col gap-5 p-4">
      <PageHeader title="Components" description="Every component, for the browser tests." />
      <Panel title="Analytics">
        <div className="flex flex-col items-start gap-4">
          <DateRangePicker value={range} onChange={setRange} />
          <PropertyFilterEditor teamId={1} filters={filters} onChange={setFilters} />
          <output data-testid="filters" className="hidden">{JSON.stringify(filters)}</output>
        </div>
      </Panel>
      <Panel title="Query">
        <CodeEditor
          label="Query"
          value={query}
          onChange={setQuery}
          onSubmit={() => setRan((count) => count + 1)}
          schema={{ events: ['event', 'timestamp', 'distinct_id'] }}
        />
        <p className="mt-2 text-muted">Ran {ran} times</p>
      </Panel>
      <Panel title="Buttons">
        <div className="flex flex-wrap items-center gap-2">
          <Button variant="primary">Primary</Button>
          <Button>Secondary</Button>
          <Button variant="ghost">Ghost</Button>
          <Button variant="danger">Danger</Button>
          <Button loading>Loading</Button>
          <Button disabled>Disabled</Button>
          <IconButton label="Edit" icon={<Pencil size={14} aria-hidden />} />
          <Menu trigger={<Button>Menu</Button>}>
            <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={() => toast.success('Duplicated', 'The copy is open.')}>
              Duplicate
            </MenuItem>
            <MenuSeparator />
            <MenuChoice
              label="Size"
              value={size}
              options={[{ value: 'a', label: 'Small' }, { value: 'b', label: 'Large' }]}
              onChange={setSize}
            />
            <MenuSeparator />
            <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => toast.error('Could not delete', 'It is in use.')}>
              Delete
            </MenuItem>
          </Menu>
          <Button onClick={() => setDialog('form')}>Dialog</Button>
          <Button onClick={() => setDialog('confirm')}>Confirm</Button>
          <Badge>Draft</Badge>
          <Badge tone="info">New</Badge>
          <Badge tone="success">On</Badge>
          <Badge tone="warning">Late</Badge>
          <Badge tone="danger">Failed</Badge>
        </div>
      </Panel>
      <Panel title="Input">
        <div className="grid gap-4 sm:grid-cols-2">
          <TextField label="Name" hint="Shown to everyone" defaultValue="Checkout" />
          <TextField label="Key" error="This key is taken." defaultValue="checkout" />
          <Field label="Browser">
            <Select options={BROWSERS} defaultValue="Edge" />
          </Field>
          <Field label="Search a browser">
            <Combobox options={BROWSERS} value={zone} onChange={setZone} />
          </Field>
          <Field label="Browsers">
            <MultiCombobox aria-label="Browsers" options={BROWSERS} values={browsers} onChange={setBrowsers} />
          </Field>
          <Field label="Notes">
            <TextArea rows={2} />
          </Field>
          <Switch label="Active" hint="Applies at once" defaultChecked />
          <Checkbox label="Tell my team" defaultChecked />
        </div>
      </Panel>
      <Panel title="5,000 rows" flush>
        <DataTable label="Many rows" columns={COLUMNS} rows={ROWS} rowKey={(row) => row.id} height="16rem" />
      </Panel>
      <Panel title="Content">
        <Tabs
          label="Example"
          value={tab}
          onChange={setTab}
          tabs={[
            { value: 'one', label: 'First', content: <CodeBlock code={'const a = 1\nconst b = 2'} label="Example" /> },
            { value: 'two', label: 'Second', content: <CopyField value="phc_example" label="token" /> },
          ]}
        />
        <div className="mt-4 flex flex-col gap-2">
          <Banner>For your information</Banner>
          <Banner tone="success">It worked</Banner>
          <Banner tone="warning">Be careful</Banner>
          <Banner tone="danger">It failed</Banner>
        </div>
      </Panel>
      <div className="grid gap-5 lg:grid-cols-3">
        <Panel flush>
          <EmptyState icon={<Inbox size={20} aria-hidden />} title="No reports" action={<Button>New report</Button>}>
            Reports you save appear here.
          </EmptyState>
        </Panel>
        <Panel flush>
          <ErrorState error={new Error('The query took too long.')} onRetry={() => undefined} />
        </Panel>
        <Panel flush>
          <LoadingState />
        </Panel>
      </div>
      <Panel title="Chart">
        <TimeSeriesChart
          title="Orders"
          results={[{ label: 'order placed', data: CHART, days: DAYS, count: 0, aggregated_value: 0, order: 0 }]}
          interval="day"
          display="bar"
          timezone="Europe/Berlin"
          weekStart={1}
        />
      </Panel>
      <Dialog open={dialog === 'form'} onOpenChange={() => setDialog(null)} title="New report" description="Give it a name.">
        <TextField label="Report name" />
        <DialogActions>
          <Button onClick={() => setDialog(null)}>Cancel</Button>
          <Button variant="primary">Create</Button>
        </DialogActions>
      </Dialog>
      <ConfirmDialog
        open={dialog === 'confirm'}
        onOpenChange={() => setDialog(null)}
        title="Delete report?"
        confirmLabel="Delete report"
        typeToConfirm="Sales"
        onConfirm={() => setDialog(null)}
      >
        Nobody can bring it back.
      </ConfirmDialog>
    </main>
  )
}

const name = window.location.pathname.split('/')[2]
const root = document.getElementById('root')
if (!root) throw new Error('no root')
createRoot(root).render(
  <QueryClientProvider client={new QueryClient()}>
    <TooltipProvider>
      {name ? <Entry name={name} /> : <Gallery />}
      <Toaster />
    </TooltipProvider>
  </QueryClientProvider>,
)
