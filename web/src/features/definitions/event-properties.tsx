import { useQuery } from '@tanstack/react-query'

import { useTeamId } from '@/app/session'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { Badge } from '@/components/badge'

import { exampleQuery, type PropertyDefinition, useEventProperties } from './api'
import { DefinitionName, TagList } from './definition-name'
import { Section, TableBox } from './section'

/** A long text, or a whole document, would fill the page. */
const LONGEST = 80
export function toExample(value: unknown): string | null {
  if (value === undefined || value === null || value === '') return null
  const text = typeof value === 'string' ? value : JSON.stringify(value)
  return text.length > LONGEST ? `${text.slice(0, LONGEST)}…` : text
}

/** The own properties that an event was seen with, each with a value of the newest one. */
export function TopProperties({ event }: { event: string }) {
  const teamId = useTeamId()
  const properties = useEventProperties(teamId, event)
  const example = useQuery(exampleQuery(teamId, event))
  const columns: Column<PropertyDefinition>[] = [
    { id: 'property', header: 'Property', cell: (item) => <DefinitionName kind="property_definitions" item={item} /> },
    { id: 'type', header: 'Type', belowOnPhone: true, cell: (item) => <Badge>{item.property_type ?? '—'}</Badge> },
    { id: 'tags', header: 'Tags', belowOnPhone: true, cell: (item) => <TagList tags={item.tags} /> },
    {
      id: 'example',
      header: 'Example',
      align: 'right',
      belowOnPhone: true,
      cell: (item) => {
        const text = toExample(example.data?.[item.name])
        return <span className="font-mono text-xs wrap-anywhere text-muted">{text ?? '—'}</span>
      },
    },
  ]
  return (
    <Section
      title="Top properties"
      description="Description and tags are shared across events. Properties that the libraries send by themselves are left out. Examples are from the newest event of the last 7 days."
    >
      <TableBox>
        <DataTable
          label={`Properties of ${event}`}
          columns={columns}
          rows={properties.rows}
          rowKey={(item) => item.id}
          error={properties.error}
          onRetry={properties.refetch}
          more={properties.more}
          empty={<EmptyState title="This event has no properties" />}
        />
      </TableBox>
    </Section>
  )
}
