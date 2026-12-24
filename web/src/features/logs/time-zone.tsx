import { useCurrentProject } from '@/app/session'
import { Field } from '@/components/field'
import { Select } from '@/components/select'

import { isText, useStored } from './stored'

const browserZone = () => Intl.DateTimeFormat().resolvedOptions().timeZone

/**
 * The time zone that logs and traces are shown in: UTC, that of the project, or that of the browser. UTC at
 * the start, as in PostHog, since that is what servers write.
 */
export function useTimeZone(): [string, (choice: string) => void] {
  const { team } = useCurrentProject()
  const [choice, setChoice] = useStored('time-zone', 'utc', isText)
  const zone = choice === 'project' ? team.timezone : choice === 'browser' ? browserZone() : 'UTC'
  return [zone, setChoice]
}

export function useZoneOptions(projectZone: string) {
  return [
    { value: 'utc', label: 'UTC' },
    { value: 'project', label: `Project (${projectZone})` },
    { value: 'browser', label: `This device (${browserZone()})` },
  ]
}

export function TimeZoneChoice({ projectZone }: { projectZone: string }) {
  const [choice, setChoice] = useStored('time-zone', 'utc', isText)
  return (
    <Field label="Time zone">
      <Select options={useZoneOptions(projectZone)} value={choice} onChange={setChoice} />
    </Field>
  )
}
