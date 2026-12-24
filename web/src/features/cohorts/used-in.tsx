import { type LinkProps, Link } from '@tanstack/react-router'
import { ChevronRight } from 'lucide-react'

import { useTeamId } from '@/app/session'
import { TEXT_LINK } from '@/features/auth/layout'
import { plural } from '@/lib/format'

import type { Usage, Uses } from './api'

interface Section extends Uses {
  title: string
  noun: string
  path: (use: Uses['results'][number], teamId: number) => string
}

/** What uses a cohort, by kind. Kinds without any are left out. */
export function sectionsOf(usage: Usage): Section[] {
  const sections: Section[] = [
    { ...usage.feature_flags, title: 'Feature flags', noun: 'feature flag', path: ({ id }, team) => `/project/${team}/feature_flags/${id}` },
    { ...usage.experiments, title: 'Experiments', noun: 'experiment', path: ({ id }, team) => `/project/${team}/experiments/${id}` },
    { ...usage.insights, title: 'Insights', noun: 'insight', path: ({ id, short_id }, team) => `/project/${team}/insights/${short_id ?? id}` },
    { ...usage.cohorts, title: 'Cohorts', noun: 'cohort', path: ({ id }, team) => `/project/${team}/cohorts/${id}` },
    // Each environment has its own setting.
    { ...usage.test_account_filters, title: 'Filter out internal and test users', noun: 'environment', path: ({ id }) => `/project/${id}/settings/filters` },
  ]
  return sections.filter(({ total }) => total > 0)
}

export function UsedInList({ sections }: { sections: Section[] }) {
  const teamId = useTeamId()
  return (
    <div className="flex flex-col gap-2">
      {sections.map(({ title, total, results, path }) => (
        <section key={title} aria-label={title}>
          <h3 className="text-xs font-semibold text-muted uppercase">
            {title}
            {total > results.length && ` (${results.length} of ${total} shown)`}
          </h3>
          <ul className="list-disc pl-4">
            {results.map((use) => (
              <li key={use.id} className="wrap-anywhere">
                <Link {...({ to: path(use, teamId) } as unknown as LinkProps)} className={TEXT_LINK}>
                  {use.name || 'Untitled'}
                </Link>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </div>
  )
}

const list = new Intl.ListFormat('en')

/** "Used in 2 feature flags and 1 insight", which opens the list of them. */
export function UsedIn({ usage }: { usage: Usage }) {
  const sections = sectionsOf(usage)
  if (sections.length === 0) return <p className="text-muted">Not used anywhere yet.</p>
  return (
    <details className="group/used">
      <summary className="flex w-fit cursor-pointer list-none items-center gap-1 rounded-sm hover:underline [&::-webkit-details-marker]:hidden">
        <ChevronRight size={14} className="shrink-0 text-muted transition-transform group-open/used:rotate-90" aria-hidden />
        Used in {list.format(sections.map(({ total, noun }) => plural(total, noun)))}
      </summary>
      <div className="mt-2 ml-4.5">
        <UsedInList sections={sections} />
      </div>
    </details>
  )
}
