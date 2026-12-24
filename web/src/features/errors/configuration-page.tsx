import { useQuery } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import type { ReactNode } from 'react'

import { useCurrentProject } from '@/app/session'
import { Panel } from '@/components/page'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { ErrorState, LoadingState } from '@/components/states'
import { History } from '@/features/discussion'
import { environmentQuery } from '@/features/settings/api'
import { SettingSwitch } from '@/features/settings/environment-page'

import { Alerting } from './alerting'
import { ErrorPages } from './parts'
import { Releases } from './releases'
import { type Section, SECTIONS } from './routes'
import { Rules } from './rules'
import { SectionHead } from './section-head'
import { Spikes } from './spikes'
import { SymbolSets } from './symbol-sets'

const route = getRouteApi('/signed-in/project/$teamId/error_tracking/configuration')

const LABELS: Record<Section, string> = {
  general: 'General',
  alerting: 'Alerting',
  spikes: 'Spike detection',
  assignment_rules: 'Auto assignment',
  grouping_rules: 'Custom grouping',
  severity_rules: 'Severity',
  tag_rules: 'Tags',
  suppression_rules: 'Suppression',
  symbol_sets: 'Symbol sets',
  releases: 'Releases',
}
const DEFAULT: Section = 'alerting'

const CONTENT: Record<Section, () => ReactNode> = {
  general: General,
  alerting: Alerting,
  spikes: Spikes,
  assignment_rules: () => <Rules kind="assignment_rules" />,
  grouping_rules: () => <Rules kind="grouping_rules" />,
  severity_rules: () => <Rules kind="severity_rules" />,
  tag_rules: () => <Rules kind="tag_rules" />,
  suppression_rules: () => <Rules kind="suppression_rules" />,
  symbol_sets: SymbolSets,
  releases: Releases,
}

/** Everything that says how exceptions are taken in, in one place with a list at the left. */
export function ConfigurationPage() {
  const { team } = useCurrentProject()
  const { section = DEFAULT } = route.useSearch()
  const navigate = route.useNavigate()
  const Content = CONTENT[section]
  return (
    <>
      <SceneHeader name="Error tracking" description="Exceptions from your apps, grouped into issues." />
      <ErrorPages />
      <div className="flex flex-col gap-4 md:flex-row md:gap-8">
        <nav aria-label="Configuration" className="hidden w-48 shrink-0 md:block">
          <ul className="sticky top-16 flex flex-col gap-px">
            {SECTIONS.map((value) => (
              <li key={value}>
                <Link
                  to="/project/$teamId/error_tracking/configuration"
                  params={{ teamId: team.id }}
                  search={{ section: value }}
                  aria-current={value === section ? 'page' : undefined}
                  className="flex h-8 items-center rounded-md px-2 text-muted hover:bg-sunken hover:text-text aria-[current=page]:bg-sunken aria-[current=page]:font-medium aria-[current=page]:text-text"
                >
                  {LABELS[value]}
                </Link>
              </li>
            ))}
          </ul>
        </nav>
        <div className="md:hidden">
          <Select
            aria-label="Part of the configuration"
            options={SECTIONS.map((value) => ({ value, label: LABELS[value] }))}
            value={section}
            onChange={(next) => void navigate({ search: { section: next }, replace: true })}
          />
        </div>
        <section key={section} aria-label={LABELS[section]} className="min-w-0 flex-1">
          <Content />
        </section>
      </div>
    </>
  )
}

function General() {
  const { team, isProjectAdmin } = useCurrentProject()
  const settings = useQuery(environmentQuery(team.id))
  return (
    <>
      <SectionHead title="General">What the app catches by itself, and what was changed here.</SectionHead>
      <div className="flex flex-col gap-4">
        <Panel
          title="Exception autocapture"
          description="Browsers can send errors that your code does not catch, without a line of code."
        >
          {settings.isPending && <LoadingState />}
          {settings.isError && <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />}
          {settings.data && (
            <SettingSwitch
              label="Enable exception autocapture"
              {...(!isProjectAdmin && { hint: 'Only administrators can change this.' })}
              checked={settings.data.settings.autocapture_exceptions_opt_in === true}
              toChange={(on) => ({ settings: { autocapture_exceptions_opt_in: on } })}
            />
          )}
          <p className="mt-3 text-muted">
            Servers and apps send exceptions through their SDK. How to set one up stands in{' '}
            <Link to="/project/$teamId/settings/install" params={{ teamId: team.id }} className="text-accent hover:underline">
              the instructions for sending events
            </Link>
            .
          </p>
        </Panel>
        <Panel title="Changes of rules">
          <History scope="ErrorTrackingRule" />
        </Panel>
      </div>
    </>
  )
}
