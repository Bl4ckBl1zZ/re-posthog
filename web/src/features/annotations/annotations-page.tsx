import { PageHeader } from '@/components/page'
import { EmptyState } from '@/components/states'

export function AnnotationsPage() {
  return (
    <>
      <PageHeader title="Annotations" />
      <EmptyState title="Not built yet">Notes on your charts will be here.</EmptyState>
    </>
  )
}
