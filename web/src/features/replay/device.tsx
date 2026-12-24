import { Tooltip } from '@/components/tooltip'
import { iconKindOf, ValueIcon } from '@/components/value-icon'

import type { Recording, SessionProperties } from './api'

/** The four facts that a row shows with a picture. */
export const FACTS = ['$browser', '$device_type', '$os', '$geoip_country_code'] as const
export type Fact = (typeof FACTS)[number]

const NAMES: Record<Fact, string> = { $browser: 'Browser', $device_type: 'Device', $os: 'System', $geoip_country_code: 'Country' }

/** Names of values that say more than what is stored. */
export function factText(fact: Fact, properties: SessionProperties | undefined): string | null {
  const value = properties?.[fact] ?? (fact === '$os' ? properties?.$os_name : undefined)
  if (value === undefined || value === '') return null
  if (fact === '$geoip_country_code') return String(properties?.$geoip_country_name ?? value)
  const version = fact === '$browser' ? properties?.$browser_version : fact === '$os' ? properties?.$os_version : undefined
  return version === undefined ? String(value) : `${value} ${version}`
}

interface FactsProps {
  properties: SessionProperties | undefined
  recording: Pick<Recording, 'snapshot_source'>
  /** With it, a click on one filters by it. */
  onFilter?: ((fact: Fact, value: string) => void) | undefined
}

/** Browser, device, system and country, as small pictures with a name. In a wide list the names stand beside them. */
export function Facts({ properties, onFilter }: FactsProps) {
  return (
    <span className="flex min-w-0 shrink-0 items-center gap-1">
      {FACTS.map((fact) => {
        const text = factText(fact, properties)
        const value = properties?.[fact] ?? (fact === '$os' ? properties?.$os_name : undefined)
        const label = `${NAMES[fact]}: ${text ?? 'unknown'}`
        const content = (
          <>
            <ValueIcon kind={iconKindOf(fact) ?? 'browser'} value={value} />
            {text !== null && (
              <span aria-hidden className="hidden max-w-24 truncate text-xs @min-[32rem]:inline">
                {text}
              </span>
            )}
          </>
        )
        if (!onFilter || value === undefined || value === '') {
          return (
            <span key={fact} title={label} className="flex h-5 items-center gap-0.5">
              {content}
              <span className="sr-only">{label}</span>
            </span>
          )
        }
        return (
          <Tooltip key={fact} content={`${label}. Click to filter by it`}>
            <button
              type="button"
              aria-label={`Filter by ${label}`}
              onClick={(event) => {
                event.stopPropagation()
                onFilter(fact, String(value))
              }}
              className="relative z-1 flex h-5 items-center gap-0.5 rounded-xs hover:bg-line hover:text-text"
            >
              {content}
            </button>
          </Tooltip>
        )
      })}
    </span>
  )
}
