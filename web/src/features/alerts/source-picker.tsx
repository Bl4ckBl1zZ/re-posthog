import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Combobox } from '@/components/combobox'
import { useSettled } from '@/lib/use-settled'

import { type Source, sourcesQuery } from './api'

interface SourcePickerProps {
  kind: 'insight' | 'dashboard'
  value: number | null
  /** Its name, while the list does not have it. */
  valueLabel: string | undefined
  onChange: (source: Source) => void
}

/** Picks an insight or a dashboard by its name. The server searches. */
export function SourcePicker({ kind, value, valueLabel, onChange }: SourcePickerProps) {
  const teamId = useTeamId()
  const [search, setSearch] = useState('')
  const [picked, setPicked] = useState<string>()
  const sources = useQuery(sourcesQuery(teamId, kind, useSettled(search)))
  const name = (source: Source) => source.name || `Untitled ${kind}`
  const label = picked ?? valueLabel
  return (
    <Combobox
      options={(sources.data ?? []).map((source) => ({ value: String(source.id), label: name(source) }))}
      value={value === null ? null : String(value)}
      {...(label !== undefined && { valueLabel: label })}
      onChange={(id) => {
        const source = sources.data?.find((item) => String(item.id) === id)
        if (!source) return
        setPicked(name(source))
        onChange(source)
      }}
      onSearch={setSearch}
      loading={sources.isPending}
      placeholder={`Choose ${kind === 'insight' ? 'an insight' : 'a dashboard'}…`}
      empty={sources.error ? sources.error.message : `No ${kind} found.`}
    />
  )
}
