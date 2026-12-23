import { PageHeader } from '@/components/page'
import { EmptyState } from '@/components/states'

export function FlagsPage() {
  return (
    <>
      <PageHeader title="Feature flags" />
      <EmptyState title="Not built yet">Feature flags will be here.</EmptyState>
    </>
  )
}
