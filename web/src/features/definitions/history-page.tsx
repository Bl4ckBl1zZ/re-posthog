import { getRouteApi } from '@tanstack/react-router'
import { History as HistoryIcon } from 'lucide-react'

import { SceneHeader } from '@/components/scene'
import { Tabs } from '@/components/tabs'
import { History } from '@/features/discussion'

const route = getRouteApi('/signed-in/project/$teamId/data-management/history')

export function DefinitionHistoryPage() {
  const { of } = route.useSearch()
  const navigate = route.useNavigate()
  return (
    <>
      <SceneHeader name="History" canEdit={false} icon={<HistoryIcon size={20} aria-hidden />} />
      <p className="mb-3 max-w-3xl text-muted">
        Only actions taken in the UI are captured in History. Automatic creation of definitions by ingestion is not shown here.
      </p>
      <Tabs
        label="Definitions"
        value={of ?? 'events'}
        onChange={(next) => void navigate({ search: { of: next === 'properties' ? next : undefined }, replace: true })}
        tabs={[
          { value: 'events', label: 'Events', content: <History scope="EventDefinition" /> },
          { value: 'properties', label: 'Properties', content: <History scope="PropertyDefinition" /> },
        ]}
      />
    </>
  )
}
