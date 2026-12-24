import { AppWindow, Earth, HelpCircle, Laptop, Monitor, Smartphone, Tablet, Terminal } from 'lucide-react'
import type { ReactNode } from 'react'

import { Tooltip } from '@/components/tooltip'

import type { Recording, SessionProperties } from './api'

/** The four facts that a row shows with a picture. */
export const FACTS = ['$browser', '$device_type', '$os', '$geoip_country_code'] as const
export type Fact = (typeof FACTS)[number]

const NAMES: Record<Fact, string> = { $browser: 'Browser', $device_type: 'Device', $os: 'System', $geoip_country_code: 'Country' }

/** The flag of a country, from its two letters. Systems without flags show the letters. */
export const flagOf = (code: string) =>
  /^[A-Z]{2}$/i.test(code) ? String.fromCodePoint(...[...code.toUpperCase()].map((letter) => 0x1f1a5 + letter.charCodeAt(0))) : ''

/** Names of values that say more than what is stored. */
export function factText(fact: Fact, properties: SessionProperties | undefined): string | null {
  const value = properties?.[fact] ?? (fact === '$os' ? properties?.$os_name : undefined)
  if (value === undefined || value === '') return null
  if (fact === '$geoip_country_code') return String(properties?.$geoip_country_name ?? value)
  const version = fact === '$browser' ? properties?.$browser_version : fact === '$os' ? properties?.$os_version : undefined
  return version === undefined ? String(value) : `${value} ${version}`
}

function picture(fact: Fact, properties: SessionProperties | undefined): ReactNode {
  const value = String(properties?.[fact] ?? '')
  const props = { size: 12, 'aria-hidden': true } as const
  if (value === '' && !(fact === '$os' && properties?.$os_name)) return <HelpCircle {...props} className="opacity-40" />
  if (fact === '$browser') return <AppWindow {...props} />
  if (fact === '$os') return <Terminal {...props} />
  if (fact === '$geoip_country_code') return flagOf(value) ? <span className="text-[0.65rem] leading-none">{flagOf(value)}</span> : <Earth {...props} />
  if (/mobile|phone/i.test(value)) return <Smartphone {...props} />
  if (/tablet/i.test(value)) return <Tablet {...props} />
  return /desktop/i.test(value) ? <Monitor {...props} /> : <Laptop {...props} />
}

interface FactsProps {
  properties: SessionProperties | undefined
  recording: Pick<Recording, 'snapshot_source'>
  /** With it, a click on one filters by it. */
  onFilter?: ((fact: Fact, value: string) => void) | undefined
}

/** Browser, device, system and country, as small pictures with a name. */
export function Facts({ properties, onFilter }: FactsProps) {
  return (
    <span className="grid shrink-0 grid-cols-2 gap-0.5 text-muted">
      {FACTS.map((fact) => {
        const text = factText(fact, properties)
        const value = properties?.[fact] ?? (fact === '$os' ? properties?.$os_name : undefined)
        const label = `${NAMES[fact]}: ${text ?? 'unknown'}`
        if (!onFilter || value === undefined || value === '') {
          return (
            <span key={fact} title={label} className="flex size-4 items-center justify-center">
              {picture(fact, properties)}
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
              className="relative z-1 flex size-4 items-center justify-center rounded-xs hover:bg-line hover:text-text"
            >
              {picture(fact, properties)}
            </button>
          </Tooltip>
        )
      })}
    </span>
  )
}
