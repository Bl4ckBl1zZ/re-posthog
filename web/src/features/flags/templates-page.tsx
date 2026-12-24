import { Link } from '@tanstack/react-router'
import { Plus } from 'lucide-react'
import type { ReactNode } from 'react'

import { useTeamId } from '@/app/session'
import { BackLink } from '@/components/back-link'
import { SceneHeader } from '@/components/scene'

import { templateIcon } from './flags-page'
import { TEMPLATES } from './model'

/** The first page of a new flag: from nothing, or from one of the usual starts. */
export function TemplatesPage() {
  return (
    <>
      <SceneHeader
        name="Create a feature flag"
        description="Choose a template or start from scratch"
        back={
          <BackLink to="/project/$teamId/feature_flags" memoryKey="flags">
            Feature flags
          </BackLink>
        }
      />
      <ul className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3" aria-label="Templates">
        <Card icon={<Plus size={20} aria-hidden />} name="Start from scratch" description="An empty flag, with every choice up to you." />
        {TEMPLATES.map(({ id, name, description }) => (
          <Card key={id} template={id} icon={templateIcon(id)} name={name} description={description} />
        ))}
      </ul>
    </>
  )
}

function Card({ template, icon, name, description }: { template?: string; icon: ReactNode; name: string; description: string }) {
  return (
    <li className="flex">
      <Link
        to="/project/$teamId/feature_flags/new"
        params={{ teamId: useTeamId() }}
        search={{ template }}
        className="flex w-full flex-col gap-1.5 rounded-lg border border-line bg-surface p-4 hover:border-accent"
      >
        <span className="mb-1 text-accent">{icon}</span>
        <span className="text-base font-semibold">{name}</span>
        <span className="text-muted">{description}</span>
      </Link>
    </li>
  )
}
