import { Plus } from 'lucide-react'
import { useState } from 'react'

import { Button } from '@/components/button'
import { Popover } from '@/components/popover'
import { isComplete, type PropertyFilter } from '@/components/property-filter'
import { filterOf, type TaxonomicItem, TaxonomicPicker } from '@/components/taxonomic-picker'

import { type Change, PropertyEditor } from './chips'
import { addFilters, type Filters } from './filters'

/** What has no value yet, and so cannot be asked for. */
type Open = { key: string; filter: PropertyFilter }

/** A fact of a recording that the list cannot be asked for. */
const NOT_HERE = 'mouse_activity_count'

/** What was picked, as filters that count at once, or as one that still needs a value. */
export function fromItem(item: TaxonomicItem): { filters: Partial<Filters> } | { open: PropertyFilter } | null {
  const { group, name, value } = item
  if (group === 'events') return { filters: { events: [String(value)] } }
  if (group === 'actions') return { filters: { event_filters: [{ action: Number(value), name }] } }
  if (group === 'recordings' || group === 'logs') return ofRecording(String(value))
  const filter = filterOf(item)
  if (filter === null) return null
  // The text of what was pressed is also in other events.
  if (group === 'autocapture_texts') return { filters: { event_filters: [{ event: '$autocapture', properties: [filter] }] } }
  return isComplete(filter) ? { filters: { properties: [filter] } } : { open: filter }
}

/** Facts of the recording itself. The number or text that they begin with is changed in the chip. */
function ofRecording(name: string): ReturnType<typeof fromItem> {
  switch (name) {
    case 'visited_page':
      return { open: { type: 'event', key: '$current_url', operator: 'icontains' } }
    case 'level':
    case 'console_error_count':
      return { filters: { levels: ['error'] } }
    case 'message':
      return { filters: { console: 'error' } }
    case 'comment_text':
      return { filters: { commented: true } }
    case 'click_count':
      return { filters: { clicks: 1 } }
    case 'keypress_count':
      return { filters: { keys: 1 } }
    case 'snapshot_source':
      return { filters: { source: 'mobile' } }
    default:
      return null
  }
}

interface AddFilterProps {
  filters: Filters
  onChange: Change
}

/** One search over everything that a recording can be found by. */
export function AddFilter({ filters, onChange }: AddFilterProps) {
  const [open, setOpen] = useState<Open | null>(null)
  const add = (change: Partial<Filters>) => onChange(addFilters(filters, change))
  if (open) {
    return (
      <Popover
        open
        label={`Value of ${open.filter.key}`}
        onOpenChange={(isOpen) => !isOpen && setOpen(null)}
        trigger={
          <Button size="sm" icon={<Plus size={14} aria-hidden />}>
            {open.filter.key}
          </Button>
        }
      >
        <div className="w-96 max-w-full p-3">
          <PropertyEditor
            key={open.key}
            filter={open.filter}
            onChange={(next) => {
              if (next) add({ properties: [next] })
              setOpen(null)
            }}
          />
        </div>
      </Popover>
    )
  }
  return (
    <TaxonomicPicker
      groups={[
        'events',
        'actions',
        'person_properties',
        'event_properties',
        'session_properties',
        'group_properties',
        'cohorts',
        'feature_flags',
        'recordings',
        'logs',
        'page_urls',
        'screens',
        'email_addresses',
        'autocapture_texts',
        'event_metadata',
        'elements',
        'sql',
      ]}
      accept={(item) => !(item.group === 'recordings' && item.value === NOT_HERE)}
      placeholder="Search for events, people, pages…"
      onPick={(item) => {
        const picked = fromItem(item)
        if (picked === null) return
        if ('open' in picked) setOpen({ key: `${item.group} ${item.value} ${Date.now()}`, filter: picked.open })
        else add(picked.filters)
      }}
      trigger={
        <Button size="sm" icon={<Plus size={14} aria-hidden />}>
          Add filter
        </Button>
      }
    />
  )
}
