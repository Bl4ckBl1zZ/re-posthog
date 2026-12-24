import { useQueries, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { FolderInput, FolderTree } from 'lucide-react'
import { useState } from 'react'

import { usePages } from '@/api/pages'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { BulkBar } from '@/components/bulk-bar'
import { Button } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Input } from '@/components/field'
import { Panel } from '@/components/page'
import { ErrorState, Skeleton } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { toast } from '@/components/toast'
import { useMutation } from '@/api/mutation'
import { useSettled } from '@/lib/use-settled'

import { acrossQuery, type FeatureFlag, flagsKey, flagsPath, type FlagThere, updateFlag } from './api'
import { CopyManyDialog } from './bulk'
import { describeRollout } from './model'
import { PickMany } from './pick-many'

/** So many columns before somebody chooses. More do not fit. */
const COLUMNS = 4
/** The server takes this many keys at once. */
const KEYS = 100

/** Turns a flag on or off in any project, after a question that names it. */
export function ProjectSwitch({ flag, project }: { flag: FlagThere; project: string }) {
  const queryClient = useQueryClient()
  const [asking, setAsking] = useState(false)
  const verb = flag.active ? 'Disable' : 'Enable'
  const change = useMutation({
    mutationFn: () => updateFlag(flag.team_id, flag.id, { active: !flag.active }),
    onSuccess: async () => {
      // Pages of every project can show it.
      await queryClient.invalidateQueries({ queryKey: ['flags'] })
      setAsking(false)
      toast.success(`${flag.key} is ${flag.active ? 'disabled' : 'enabled'} in ${project}`)
    },
  })
  if (flag.archived) return <Badge>Archived</Badge>
  return (
    <>
      <Switch
        label={
          <>
            {flag.active ? 'Enabled' : 'Disabled'}
            <span className="sr-only">
              : {flag.key} in {project}
            </span>
          </>
        }
        checked={flag.active}
        onChange={() => {
          change.reset()
          setAsking(true)
        }}
      />
      <ConfirmDialog
        open={asking}
        onOpenChange={setAsking}
        title={`${verb} this flag in ${project}?`}
        confirmLabel={verb}
        pending={change.isPending}
        error={change.error}
        onConfirm={() => change.mutate()}
      >
        {flag.active
          ? 'It is rolled back at once for everybody that its release conditions fit there.'
          : 'It is released at once to everybody that its release conditions fit there.'}
      </ConfirmDialog>
    </>
  )
}

/** The flags of this project, and what is with them in the others. */
export function ProjectsGrid() {
  const teamId = useTeamId()
  const [text, setText] = useState('')
  const search = useSettled(text.trim())
  const query = { search, limit: KEYS }
  const flags = usePages<FeatureFlag>([...flagsKey(teamId), 'grid', query], flagsPath(teamId), query)
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [picked, setPicked] = useState<number[] | null>(null)
  const [copying, setCopying] = useState(false)
  const keys = (flags.rows ?? []).map(({ key }) => key)
  // One request for each page of flags, and all of them stay up to date.
  const parts = Array.from({ length: Math.ceil(keys.length / KEYS) }, (_, index) => keys.slice(index * KEYS, (index + 1) * KEYS))
  const across = useQueries({ queries: parts.map((part) => acrossQuery(teamId, part)) })
  const known = new Map(across.flatMap(({ data }) => data?.flags ?? []).map((flag) => [`${flag.team_id} ${flag.key}`, flag]))
  const projects = across.find(({ data }) => data)?.data?.projects ?? []
  const failed = across.find(({ error }) => error)
  const others = projects.filter(({ id }) => id !== teamId)
  const shown = projects.filter(({ id }, index) => id === teamId || (picked === null ? index < COLUMNS : picked.includes(id)))
  const columns: Column<FeatureFlag>[] = [
    {
      id: 'flag',
      header: 'Flag',
      cell: (flag) => (
        <Link
          className="flex min-w-0 flex-col hover:underline"
          to="/project/$teamId/feature_flags/$flagId"
          params={{ teamId, flagId: String(flag.id) }}
          search={{}}
        >
          <span className="font-medium wrap-anywhere">{flag.name || flag.key}</span>
          <span className="font-mono text-xs text-muted wrap-anywhere">{flag.key}</span>
        </Link>
      ),
    },
    ...shown.map(
      ({ id, name }): Column<FeatureFlag> => ({
        id: `project-${id}`,
        header: id === teamId ? `${name} (current)` : name,
        belowOnPhone: true,
        cell: (flag) => {
          const there = known.get(`${id} ${flag.key}`)
          if (!there) return across.some(({ isPending }) => isPending) ? <Skeleton className="h-4 w-24" /> : <Badge>Not in this project</Badge>
          return (
            <span className="flex flex-col items-start gap-0.5">
              <ProjectSwitch flag={there} project={name} />
              <Link
                className="text-xs text-muted hover:underline"
                to="/project/$teamId/feature_flags/$flagId"
                params={{ teamId: id, flagId: String(there.id) }}
                search={{}}
              >
                {describeRollout(there)}
              </Link>
            </span>
          )
        },
      }),
    ),
  ]
  return (
    <section aria-label="Feature flags across projects" className="flex flex-col gap-3">
      <div>
        <h2 className="text-base font-semibold">Feature flags across projects</h2>
        <p className="text-muted">Compare the status and the rollout of each flag across the projects of your organization.</p>
      </div>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="w-full max-w-80">
          <Input
            type="search"
            aria-label="Search flags by name or key"
            placeholder="Search flags by name or key"
            value={text}
            onValueChange={(next) => {
              setText(next)
              // What is ticked must be in the list, or it could not be copied.
              setSelected(new Set())
            }}
          />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <BulkBar count={selected.size} onClear={() => setSelected(new Set())}>
            <Button
              size="sm"
              icon={<FolderInput size={14} aria-hidden />}
              disabledReason={others.length === 0 ? 'Your organization has only one project' : undefined}
              onClick={() => setCopying(true)}
            >
              Copy to projects
            </Button>
          </BulkBar>
          <FolderTree size={14} aria-hidden className="text-muted" />
          <PickMany
            label="Projects to compare"
            none="Choose projects"
            options={others.map(({ id, name }) => ({ value: id, label: name }))}
            values={picked ?? shown.filter(({ id }) => id !== teamId).map(({ id }) => id)}
            onChange={setPicked}
          />
        </div>
      </div>
      {failed?.error ? (
        <ErrorState error={failed.error} onRetry={() => void failed.refetch()} />
      ) : (
        <Panel flush>
          <DataTable
            label="Feature flags across projects"
            columns={columns}
            rows={flags.rows}
            rowKey={({ id }) => id}
            error={flags.error}
            onRetry={flags.refetch}
            more={flags.more}
            autoLoad
            selection={{ selected, onChange: setSelected }}
            empty={<p className="px-4 py-6 text-muted">No flags match your search.</p>}
          />
        </Panel>
      )}
      {copying && (
        <CopyManyDialog
          teamId={teamId}
          flags={(flags.rows ?? []).filter(({ id }) => selected.has(String(id))).map(({ id, key }) => ({ id, key }))}
          onClose={(copied) => {
            setCopying(false)
            if (copied) setSelected(new Set())
          }}
        />
      )}
    </section>
  )
}
