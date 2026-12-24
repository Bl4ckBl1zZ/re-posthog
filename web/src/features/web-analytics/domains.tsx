import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Check, Globe, Plus } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useQueryRun } from '@/api/query'
import { useCurrentProject, useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Popover } from '@/components/popover'
import { environmentQuery, updateEnvironment } from '@/features/settings/api'
import { cx } from '@/lib/cx'

import { useWebState } from './use-search'

/** `https://shop.example.com/de` is about `shop.example.com`. One with `*` stands for many, so nothing can be picked. */
export function hostOf(url: string): string | null {
  if (url.includes('*') || !URL.canParse(url)) return null
  return new URL(url).host || null
}

/** The sites of the project, in the order of its settings. */
export function useDomains() {
  const { data, isPending } = useQuery(environmentQuery(useTeamId()))
  const urls = data?.app_urls ?? []
  return { urls, hosts: [...new Set(urls.flatMap((url) => hostOf(url) ?? []))], isPending }
}

/** Where page views come from that no address of the settings stands for. */
const HOSTS = `SELECT properties.$host AS host, count() AS views FROM events
WHERE event = '$pageview' AND timestamp > now() - INTERVAL 7 DAY AND properties.$host != NULL AND properties.$host != ''
GROUP BY host ORDER BY views DESC, host LIMIT 20`

const isFit = (urls: readonly string[], host: string) =>
  urls.some((url) => {
    if (!url.includes('*')) return hostOf(url) === host
    const pattern = url.replace(/^https?:\/\//, '').replace(/\/.*$/, '')
    return new RegExp(`^${pattern.replace(/[.+?^${}()|[\]\\]/g, '\\$&').replaceAll('*', '.*')}$`).test(host)
  })

/** Shows one site, or all. */
export function DomainPicker() {
  const { search, change } = useWebState()
  const { hosts } = useDomains()
  const [open, setOpen] = useState(false)
  const hasHostFilter = search.filters?.some(({ type, key }) => type === 'event' && key === '$host') ?? false
  const all = hasHostFilter ? 'All domains (host filter active)' : 'All domains'
  // One from a link can be gone from the settings by now.
  const options = search.domain && !hosts.includes(search.domain) ? [...hosts, search.domain] : hosts
  const pick = (domain: string | undefined) => {
    setOpen(false)
    change({ domain })
  }
  const option = (label: string, value: string | undefined) => (
    <li key={label}>
      <button
        type="button"
        aria-current={search.domain === value || undefined}
        onClick={() => pick(value)}
        className="flex w-full items-center gap-2 rounded-sm px-2 py-1.5 text-left hover:bg-sunken"
      >
        <span className="min-w-0 flex-1 truncate">{label}</span>
        <Check size={14} aria-hidden className={cx('shrink-0 text-accent', search.domain !== value && 'invisible')} />
      </button>
    </li>
  )
  return (
    <Popover
      label="Domain"
      align="end"
      open={open}
      onOpenChange={setOpen}
      trigger={
        <Button icon={<Globe size={14} aria-hidden />} aria-label={`Domain: ${search.domain ?? all}`}>
          <span className="max-w-48 truncate">{search.domain ?? all}</span>
        </Button>
      }
    >
      <div className="w-72">
        <ul className="max-h-64 overflow-y-auto p-1">
          {option(all, undefined)}
          {options.map((host) => option(host, host))}
        </ul>
        <AddDomain />
      </div>
    </Popover>
  )
}

/** Sites that send page views but are not in the settings, and a box for any other. */
function AddDomain() {
  const teamId = useTeamId()
  const { isProjectAdmin } = useCurrentProject()
  const client = useQueryClient()
  const { urls, isPending } = useDomains()
  const [typing, setTyping] = useState(false)
  const run = useQueryRun<[string, number][]>(teamId, isPending ? null : { query: { kind: 'HogQLQuery', query: HOSTS, tags: { productKey: 'web_analytics', name: 'hosts' } } })
  const suggestions = (run.data?.results ?? []).map(([host]) => host).filter((host) => !isFit(urls, host))
  const add = useMutation({
    mutationFn: (url: string) => updateEnvironment(teamId, { app_urls: [...urls, url] }),
    onSuccess: (settings) => {
      client.setQueryData(environmentQuery(teamId).queryKey, settings)
      setTyping(false)
    },
  })
  if (!isProjectAdmin) return <p className="border-t border-line p-3 text-xs text-muted">Administrators of the project can add domains.</p>
  return (
    <div className="flex flex-col gap-2 border-t border-line p-2">
      {typing ? (
        <Form<{ app_urls: string }>
          error={add.error}
          onSubmit={({ app_urls: text }) => {
            const url = text.trim()
            add.mutate(/^https?:\/\//.test(url) ? url : `https://${url}`)
          }}
        >
          <TextField label="Address of a site" name="app_urls" hideLabel required autoFocus placeholder="https://example.com" />
          <div className="flex justify-end gap-2">
            <Button size="sm" onClick={() => setTyping(false)}>
              Cancel
            </Button>
            <Button size="sm" type="submit" variant="primary" loading={add.isPending}>
              Add
            </Button>
          </div>
        </Form>
      ) : (
        <>
          {suggestions.length > 0 && (
            <>
              <h3 className="px-1 text-xs text-muted">Suggestions</h3>
              <ul className="flex flex-col gap-1">
                {suggestions.slice(0, 3).map((host) => (
                  <li key={host} className="flex items-center gap-2 px-1">
                    <span className="min-w-0 flex-1 truncate text-xs" title={host}>
                      {host}
                    </span>
                    <Button size="sm" aria-label={`Add ${host}`} loading={add.isPending && add.variables === `https://${host}`} onClick={() => add.mutate(`https://${host}`)}>
                      Add
                    </Button>
                  </li>
                ))}
              </ul>
            </>
          )}
          {add.error && <p className="px-1 text-xs text-danger">{add.error.message}</p>}
          <Button
            size="sm"
            variant="ghost"
            icon={<Plus size={14} aria-hidden />}
            onClick={() => {
              add.reset()
              setTyping(true)
            }}
          >
            Add authorized URL
          </Button>
        </>
      )}
    </div>
  )
}
