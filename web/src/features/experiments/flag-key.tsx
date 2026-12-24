import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { ExternalLink, Flag, X } from 'lucide-react'
import { useState } from 'react'

import { type Page, request } from '@/api/request'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Dialog } from '@/components/dialog'
import { Field, Input } from '@/components/field'
import { DataTable, type Sort } from '@/components/table'
import { type FeatureFlag, flagsKey, flagsPath, useFlagWithKey } from '@/features/flags/api'
import { variantsOf } from '@/features/flags/model'
import { Pager } from '@/features/flags/pager'
import { useSettled } from '@/lib/use-settled'

import { cleanKey } from './status'

/** Why an experiment cannot use this flag. */
export function unfit(flag: FeatureFlag): string | undefined {
  if (flag.deleted) return 'This flag was deleted'
  if (flag.archived) return 'This flag is archived'
  if (variantsOf(flag.filters).length < 2) return 'An experiment needs a flag with at least two variants'
  return undefined
}

const PAGE = 20

interface PickerProps {
  /** Whose flags. */
  teamId: number
  onPick: (flag: FeatureFlag) => void
  onClose: () => void
}

export function FlagPicker({ teamId, onPick, onClose }: PickerProps) {
  const [text, setText] = useState('')
  const [page, setPage] = useState(1)
  const [sort, setSort] = useState<Sort>({ column: 'created_at', descending: true })
  const search = useSettled(text.trim())
  const query = {
    type: 'multivariant',
    search: search === '' ? undefined : search,
    order: `${sort.descending ? '-' : ''}${sort.column}`,
    limit: PAGE,
    offset: (page - 1) * PAGE,
  }
  const flags = useQuery({
    queryKey: [...flagsKey(teamId), 'list', query],
    queryFn: ({ signal }) => request<Page<FeatureFlag>>('GET', flagsPath(teamId), { query, signal }),
    placeholderData: keepPreviousData,
  })
  return (
    <Dialog open size="lg" onOpenChange={(open) => !open && onClose()} title="Choose an existing feature flag">
      <div className="flex flex-col gap-3">
        <p className="text-muted">
          Select an existing multivariate feature flag to use with this experiment. The variant keyed <code>control</code> is used as the
          analysis baseline, or the first variant if there is none.
        </p>
        <Input
          type="search"
          aria-label="Search for feature flags"
          placeholder="Search for feature flags"
          value={text}
          onValueChange={(next) => {
            setText(next)
            setPage(1)
          }}
        />
        <div className="rounded-lg border border-line">
          <DataTable
            label="Feature flags"
            rows={flags.data?.results}
            rowKey={({ id }) => id}
            error={flags.error}
            onRetry={() => void flags.refetch()}
            sort={sort}
            onSortChange={(next) => {
              setSort(next)
              setPage(1)
            }}
            empty={<p className="px-4 py-6 text-muted">No feature flags match these filters.</p>}
            columns={[
              {
                id: 'key',
                header: 'Key',
                sortValue: ({ key }) => key,
                cell: ({ id, key }) => (
                  <span className="flex items-center gap-1.5">
                    <span className="font-mono text-xs font-medium wrap-anywhere">{key}</span>
                    <a href={`/project/${teamId}/feature_flags/${id}`} target="_blank" rel="noreferrer" aria-label={`Open ${key} in a new tab`} className="text-muted">
                      <ExternalLink size={12} aria-hidden />
                    </a>
                  </span>
                ),
              },
              { id: 'name', header: 'Name', belowOnPhone: true, cell: ({ name }) => <span className="line-clamp-2">{name}</span> },
              {
                id: 'select',
                header: 'Select',
                hideHeader: true,
                align: 'right',
                cell: (flag) => (
                  <Button
                    size="sm"
                    aria-label={`Select ${flag.key}`}
                    disabledReason={unfit(flag)}
                    onClick={() => {
                      onPick(flag)
                      onClose()
                    }}
                  >
                    Select
                  </Button>
                ),
              },
            ]}
          />
          <Pager page={page} size={PAGE} count={flags.data?.count ?? 0} noun={['flag', 'flags']} onChange={setPage} />
        </div>
      </div>
    </Dialog>
  )
}

interface KeyFieldProps {
  /** The project that the flag is in. */
  teamId: number
  value: string
  onChange: (key: string) => void
  /** The existing flag that was chosen. */
  flag: FeatureFlag | null
  onFlag: (flag: FeatureFlag | null) => void
  /** Of the page, such as that it is missing. */
  error?: string | undefined
}

/** The key of a new flag, checked while somebody types, or the choice of one that is there. */
export function FlagKeyField({ teamId, value, onChange, flag, onFlag, error }: KeyFieldProps) {
  const [isPicking, setPicking] = useState(false)
  const settled = useSettled(value.trim())
  const found = useFlagWithKey(teamId, flag ? '' : settled)
  const taken = !flag && settled === value.trim() ? (found.data ?? null) : null
  const picker = isPicking && <FlagPicker teamId={teamId} onPick={onFlag} onClose={() => setPicking(false)} />
  if (flag) {
    return (
      <div className="flex flex-col gap-1">
        <span className="font-medium">Feature flag</span>
        <div className="flex items-center gap-2 rounded-md border border-line px-3 py-2">
          <Flag size={14} aria-hidden className="shrink-0 text-muted" />
          <span className="flex min-w-0 flex-1 flex-col">
            <span className="font-mono text-xs font-medium wrap-anywhere">{flag.key}</span>
            <span className="text-xs text-muted">
              {variantsOf(flag.filters)
                .map(({ key, rollout_percentage: share }) => `${key} ${share}%`)
                .join(', ')}
            </span>
          </span>
          <Button size="sm" onClick={() => setPicking(true)}>
            Change
          </Button>
          <IconButton size="sm" label="Do not use this flag" icon={<X size={14} aria-hidden />} onClick={() => onFlag(null)} />
        </div>
        {picker}
      </div>
    )
  }
  const reason = taken ? unfit(taken) : undefined
  return (
    <div className="flex flex-col gap-1.5">
      <Field
        name="feature_flag_key"
        label="Feature flag key"
        hint="The experiment uses this flag to decide which variant each person sees. Your code asks for it."
        error={error}
      >
        <Input
          mono
          autoComplete="off"
          placeholder="e.g. new-checkout-flow-test"
          value={value}
          aria-busy={found.isFetching}
          onValueChange={(text) => onChange(cleanKey(text))}
        />
      </Field>
      {taken && (
        <Banner tone="warning">
          <span className="flex flex-wrap items-center gap-2">
            <span className="min-w-0 flex-1">
              A feature flag with this key already exists.{reason !== undefined && ` ${reason}, so choose another key.`}
            </span>
            {reason === undefined && (
              <Button size="sm" onClick={() => onFlag(taken)}>
                Use this flag
              </Button>
            )}
          </span>
        </Banner>
      )}
      <p className="text-xs text-muted">
        Do you have a feature flag already?{' '}
        <button type="button" className="rounded-sm text-accent hover:underline" onClick={() => setPicking(true)}>
          Select existing flag
        </button>
      </p>
      {picker}
    </div>
  )
}
