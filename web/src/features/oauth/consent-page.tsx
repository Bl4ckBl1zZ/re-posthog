import { useQuery } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Select } from '@/components/select'
import { ErrorState, LoadingState } from '@/components/states'
import { Checkbox } from '@/components/switch'

import { type Access, areasOf, chosenScopes, type Level } from './access'
import { type Authorization, authorizationQuery, type AuthorizeRequest, browser, decide, type Decision, readRequest } from './api'

function Page({ title, children }: { title: string; children: ReactNode }) {
  return (
    <main className="flex min-h-dvh flex-col items-center px-4 py-10">
      <title>{`${title} · Analytics`}</title>
      <div className="w-full max-w-lg">
        <div className="mb-5 flex items-center gap-2 font-semibold">
          <img src="/icon.svg" alt="" className="size-7" />
          Analytics
        </div>
        <div className="flex flex-col gap-5 rounded-lg border border-line bg-surface p-5">
          <h1 className="text-lg font-semibold break-words">{title}</h1>
          {children}
        </div>
      </div>
    </main>
  )
}

export function ConsentPage() {
  const asked = readRequest({ ...getRouteApi('/signed-in/oauth/authorize').useSearch() })
  const authorization = useQuery(authorizationQuery(asked))
  if (authorization.error) {
    // Nothing is sent to an address that is not known to be that of the app.
    return (
      <Page title="This app cannot be connected">
        <ErrorState error={authorization.error} onRetry={() => void authorization.refetch()} />
      </Page>
    )
  }
  if (!authorization.data) return <LoadingState />
  return <Consent asked={asked} authorization={authorization.data} />
}

function Consent({ asked, authorization }: { asked: AuthorizeRequest; authorization: Authorization }) {
  const { app, problem } = authorization
  const answer = useMutation({
    mutationFn: (decision: Decision) => decide(asked, decision),
    onSuccess: ({ url }) => browser.leaveTo(url),
    gcTime: 0,
  })
  const refuse = () => answer.mutate({ allow: false })
  if (answer.isSuccess) {
    return (
      <Page title={`Back to ${app.name}`}>
        <p>The app has its answer. If nothing happens, you can close this page.</p>
      </Page>
    )
  }
  if (problem !== null) {
    return (
      <Page title={`${app.name} cannot be connected`}>
        <Banner tone="danger">{problem}</Banner>
        <Destination authorization={authorization} />
        {answer.error && <Banner tone="danger">{answer.error.message}</Banner>}
        <div>
          <Button onClick={refuse} loading={answer.isPending}>
            Go back to the app
          </Button>
        </div>
      </Page>
    )
  }
  return (
    <Page title={`Connect ${app.name}?`}>
      <Destination authorization={authorization} />
      <Choices
        authorization={authorization}
        pending={answer.isPending}
        error={answer.error}
        onAllow={(decision) => answer.mutate({ ...decision, allow: true })}
        onRefuse={refuse}
      />
    </Page>
  )
}

/** All that is sure is where the answer goes. The name is only what the app says about itself. */
function Destination({ authorization }: { authorization: Authorization }) {
  const { app, redirect_uri, redirect_host, redirect_target } = authorization
  const where = {
    website: (
      <>
        Your browser then goes to <strong className="break-all">{redirect_host}</strong>, which gets the access. Go on
        only if you know this site.
      </>
    ),
    computer: (
      <>
        A program on this computer gets the access, at <strong className="break-all">{redirect_host}</strong>. Go on
        only if you have just started this in it.
      </>
    ),
    app: (
      <>
        The app on this device that opens <strong className="break-all">{redirect_host}:</strong> links gets the
        access. Go on only if you have just started this in it.
      </>
    ),
  }[redirect_target]
  return (
    <section aria-label="Who gets access" className="flex flex-col gap-2">
      <p>{where}</p>
      <code className="rounded-md bg-sunken px-2 py-1 font-mono text-xs break-all">{redirect_uri}</code>
      <p className="text-muted">
        {app.host === null ? (
          <>The app says that it is “{app.name}”. Nobody has checked this.</>
        ) : (
          <>
            “{app.name}” is described by <strong className="break-all">{app.host}</strong>.
          </>
        )}
      </p>
    </section>
  )
}

type Where = 'all' | 'organization' | 'projects'

const LEVELS: { value: Level; label: string }[] = [
  { value: 'none', label: 'No access' },
  { value: 'read', label: 'Read' },
  { value: 'write', label: 'Read and change' },
]

interface ChoicesProps {
  authorization: Authorization
  pending: boolean
  error: Error | null
  onAllow: (decision: Omit<Decision, 'allow'>) => void
  onRefuse: () => void
}

function Choices({ authorization, pending, error, onAllow, onRefuse }: ChoicesProps) {
  const { app, organizations, projects, current_team } = authorization
  const areas = areasOf(authorization.scopes, authorization.basic_scopes)
  const canWrite = areas.some((area) => area.canWrite)
  const [access, setAccess] = useState<Access>('read')
  const [levels, setLevels] = useState<Record<string, Level>>({})
  const [where, setWhere] = useState<Where>('all')
  const [organization, setOrganization] = useState(organizations[0]?.id ?? '')
  const [teams, setTeams] = useState<number[]>([])
  const [preferred, setPreferred] = useState<string>(String(current_team ?? ''))

  const all = projects.flatMap((project) =>
    project.environments.map((environment) => ({
      id: environment.id,
      organization: project.organization_id,
      name: project.environments.length === 1 ? project.name : `${project.name}: ${environment.name}`,
    })),
  )
  const nameOf = (id: string) => organizations.find((one) => one.id === id)?.name ?? ''
  const visible = all.filter(({ id, organization: owner }) => {
    if (where === 'organization') return owner === organization
    return where === 'all' || teams.includes(id)
  })
  const usual = visible.find(({ id }) => String(id) === preferred) ?? (preferred === 'none' ? undefined : visible[0])
  const scopes = chosenScopes(areas, access, levels)
  const isReady = scopes.length > 0 && (where !== 'projects' || teams.length > 0)

  const allow = () =>
    onAllow({
      scopes,
      ...(where === 'projects' && { scoped_teams: teams }),
      ...(where === 'organization' && { scoped_organizations: [organization] }),
      default_team: usual?.id ?? null,
    })

  return (
    <>
      <section className="flex flex-col gap-2">
        <h2 className="font-medium">What it may do</h2>
        <Select
          aria-label="What it may do"
          options={[
            { value: 'read', label: 'Only read', description: 'It can look at everything below and change nothing' },
            ...(canWrite
              ? [{ value: 'write' as const, label: 'Read and change', description: 'It can also make, change and delete things' }]
              : []),
            { value: 'custom', label: 'Choose', description: 'For each kind of data' },
          ]}
          value={access}
          onChange={setAccess}
        />
        {access === 'write' && (
          <Banner tone="warning">
            {app.name} can change and delete what you can, such as flags and dashboards that are in use.
          </Banner>
        )}
        {access === 'custom' ? (
          <ul className="max-h-72 overflow-y-auto rounded-md border border-line p-1" aria-label="Access by area">
            {areas.map(({ object, label, canWrite: isWritable, isBasic }) => (
              <li key={object} className="flex items-center justify-between gap-3 py-0.5 pl-2">
                {label}
                <Select
                  aria-label={`Access to ${label}`}
                  inline
                  options={LEVELS.filter(({ value }) => (value === 'write' ? isWritable : value === 'read' || !isBasic))}
                  value={levels[object] ?? 'read'}
                  onChange={(level) => setLevels({ ...levels, [object]: level })}
                />
              </li>
            ))}
          </ul>
        ) : (
          <p className="text-muted">{areas.map(({ label }) => label).join(', ')}</p>
        )}
        <p className="text-xs text-muted">
          It always sees your name, your e-mail address and the names of these projects. It can never do more than you.
        </p>
      </section>

      <section className="flex flex-col gap-2">
        <h2 className="font-medium">Where</h2>
        <Select
          aria-label="Where"
          options={[
            { value: 'all', label: 'All projects', description: 'Also those that you join later' },
            ...(organizations.length > 1
              ? [{ value: 'organization' as const, label: 'One organisation', description: 'Also projects that it gets later' }]
              : []),
            { value: 'projects', label: 'Only some projects' },
          ]}
          value={where}
          onChange={setWhere}
        />
        {where === 'organization' && (
          <Select
            aria-label="Organisation"
            options={organizations.map(({ id, name }) => ({ value: id, label: name }))}
            value={organization}
            onChange={setOrganization}
          />
        )}
        {where === 'projects' && (
          <div role="group" aria-label="Projects" className="flex max-h-60 flex-col gap-2 overflow-y-auto rounded-md border border-line p-3">
            {all.map(({ id, name, organization: owner }) => (
              <Checkbox
                key={id}
                label={organizations.length > 1 ? `${name} (${nameOf(owner)})` : name}
                checked={teams.includes(id)}
                onChange={(checked) => setTeams(checked ? [...teams, id] : teams.filter((one) => one !== id))}
              />
            ))}
          </div>
        )}
        {visible.length > 1 && (
          <>
            <p className="mt-1 font-medium">Project to use if you name none</p>
            <Select
              aria-label="Project to use if you name none"
              options={[
                ...visible.map(({ id, name }) => ({ value: String(id), label: name })),
                { value: 'none', label: 'None: the app has to say it each time' },
              ]}
              value={usual ? String(usual.id) : 'none'}
              onChange={setPreferred}
            />
          </>
        )}
      </section>

      {error && <Banner tone="danger">{error.message}</Banner>}
      <div className="flex flex-wrap gap-2">
        <Button variant="primary" onClick={allow} loading={pending} disabled={!isReady}>
          Allow
        </Button>
        <Button onClick={onRefuse} disabled={pending}>
          Cancel
        </Button>
      </div>
      <p className="text-xs text-muted">You can end this at any time in Settings, Connected apps.</p>
    </>
  )
}
