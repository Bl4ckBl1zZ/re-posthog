import { useQuery } from '@tanstack/react-query'
import { X } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { IconButton } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { Field } from '@/components/field'
import { useFlagChoices } from '@/components/property-filter/api'
import { Select } from '@/components/select'
import { useSettled } from '@/lib/use-settled'

import { flagVariantsQuery, type LinkedFlag } from './api'

interface FlagChoiceProps {
  label: string
  hint?: string
  flag: LinkedFlag | null
  /** Where its number is not known. */
  flagKey?: string | null
  onChange: (flag: LinkedFlag | null) => void
  withVariant?: boolean
  disabled?: boolean
}

const ANY = ''

/** A feature flag, and one of its variants if it has some. */
export function FlagChoice({ label, hint, flag, flagKey = flag?.key ?? null, onChange, withVariant = false, disabled = false }: FlagChoiceProps) {
  const teamId = useTeamId()
  const [search, setSearch] = useState('')
  const flags = useFlagChoices(teamId, useSettled(search.trim()))
  const variants = useQuery({ ...flagVariantsQuery(teamId, flag?.id ?? 0), enabled: withVariant && flag !== null })
  const chosen = flag?.variant ?? ANY
  // One that the flag has no more is still what counts.
  const names = [...new Set([...(variants.data ?? []), ...(chosen === ANY ? [] : [chosen])])]
  return (
    <>
      <Field label={label} hint={hint}>
        <div className="flex gap-1.5">
          <div className="min-w-0 flex-1">
            <Combobox
              options={(flags.data ?? []).map(({ id, key }) => ({ value: String(id), label: key }))}
              value={flagKey === null ? null : flag ? String(flag.id) : flagKey}
              {...(flagKey !== null && { valueLabel: flagKey })}
              onSearch={setSearch}
              loading={flags.isFetching}
              placeholder="No flag"
              disabled={disabled}
              onChange={(value) => {
                const next = flags.data?.find(({ id }) => String(id) === value)
                if (next) onChange({ id: next.id, key: next.key })
              }}
            />
          </div>
          {flagKey !== null && !disabled && <IconButton label="Remove the flag" icon={<X size={14} aria-hidden />} onClick={() => onChange(null)} />}
        </div>
      </Field>
      {withVariant && flag !== null && names.length > 0 && (
        <Field label="Variant of the flag">
          <Select
            options={[{ value: ANY, label: 'Any variant' }, ...names.map((name) => ({ value: name, label: name }))]}
            value={chosen}
            onChange={(variant) => onChange({ id: flag.id, key: flag.key, ...(variant !== ANY && { variant }) })}
            disabled={disabled}
          />
        </Field>
      )}
    </>
  )
}
