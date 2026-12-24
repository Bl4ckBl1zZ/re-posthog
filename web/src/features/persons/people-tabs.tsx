import { useGroupTypes } from '@/components/property-filter/api'
import { LinkTabs } from '@/features/events/link-tabs'

import { pluralOf } from './group-names'

const capital = (text: string) => text.charAt(0).toUpperCase() + text.slice(1)

/** Persons, cohorts and every type of group, above the title of each. */
export function PeopleTabs({ teamId }: { teamId: number }) {
  const types = useGroupTypes(teamId).data ?? []
  return (
    <LinkTabs
      label="People and groups"
      tabs={[
        { label: 'Persons', link: { to: '/project/$teamId/persons', params: { teamId } } },
        { label: 'Cohorts', link: { to: '/project/$teamId/cohorts', params: { teamId } } },
        ...types.map((type) => ({ label: capital(pluralOf(type)), link: { to: '/project/$teamId/groups/$index' as const, params: { teamId, index: type.group_type_index } } })),
        // Without a type, the page says how to get one.
        ...(types.length === 0 ? [{ label: 'Groups', link: { to: '/project/$teamId/groups' as const, params: { teamId } } }] : []),
      ]}
    />
  )
}
