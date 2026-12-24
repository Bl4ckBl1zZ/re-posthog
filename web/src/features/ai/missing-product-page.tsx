import { getRouteApi } from '@tanstack/react-router'
import { Unplug } from 'lucide-react'

import { useTeamId } from '@/app/session'
import { AppLink } from '@/components/app-link'
import { Panel } from '@/components/page'
import { SceneHeader } from '@/components/scene'
import { EmptyState } from '@/components/states'

import { MISSING } from './missing'

const route = getRouteApi('/signed-in/project/$teamId/missing/$product')

/** Texts have names of code in backquotes. */
const withCode = (text: string) =>
  text.split('`').map((part, index) => (index % 2 === 0 ? part : <code key={index} className="font-mono text-xs">{part}</code>))

/** Old addresses of products that are not in this app lead here, so that people know it is not their mistake. */
export function MissingProductPage() {
  const teamId = useTeamId()
  const { product } = route.useParams()
  const found = Object.hasOwn(MISSING, product) ? MISSING[product] : undefined
  if (!found) return <EmptyState icon={<Unplug size={20} aria-hidden />} title="Page not found">Nothing has this address.</EmptyState>
  return (
    <>
      <SceneHeader name={found.name} icon={<Unplug size={18} aria-hidden />} />
      <Panel>
        <div className="flex max-w-2xl flex-col gap-3">
          <p className="font-medium">{found.name} is not part of this app.</p>
          <p className="text-muted">What it was for in PostHog: {withCode(found.what)}</p>
          <p>{found.instead === null ? 'There is nothing like it here.' : <><strong>Instead:</strong> {withCode(found.instead)}</>}</p>
          {found.links && (
            <ul aria-label="Pages for it" className="flex flex-wrap gap-4">
              {found.links.map(({ label, to }) => (
                <li key={to}>
                  <AppLink href={`/project/${teamId}/${to}`} className="font-medium text-accent hover:underline">
                    {label}
                  </AppLink>
                </li>
              ))}
            </ul>
          )}
        </div>
      </Panel>
    </>
  )
}
