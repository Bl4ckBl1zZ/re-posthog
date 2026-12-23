import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Panel } from '@/components/page'
import { useGroupTypes } from '@/components/property-filter/api'

import { type FeatureFlag, testFlag } from './api'

/** Asks the server what one person gets, and why. */
export function FlagTest({ flag }: { flag: FeatureFlag }) {
  const teamId = useTeamId()
  const types = useGroupTypes(teamId)
  const test = useMutation({
    mutationFn: ({ distinct_id, ...groups }: Record<string, string>) =>
      testFlag(teamId, flag.id, {
        distinct_id: (distinct_id ?? '').trim(),
        groups: Object.fromEntries(Object.entries(groups).filter(([, key]) => key !== '')),
      }),
  })
  const usesGroups =
    typeof flag.filters?.aggregation_group_type_index === 'number' ||
    (flag.filters?.groups ?? []).some((condition) => typeof condition.aggregation_group_type_index === 'number')
  const { data } = test
  const isOn = data !== undefined && data.result !== false
  return (
    <Panel title="Test it for somebody" description="What this person gets now, with the properties that the server knows.">
      <div className="flex max-w-2xl flex-col gap-5">
        <Form<Record<string, string>> onSubmit={test.mutate} error={test.error}>
          <TextField label="Distinct ID" name="distinct_id" required autoComplete="off" mono />
          {usesGroups &&
            types.data?.map((type) => (
              <TextField
                key={type.group_type}
                label={`${type.name_singular ?? type.group_type} (key of the group)`}
                name={type.group_type}
                autoComplete="off"
                mono
              />
            ))}
          <div>
            <Button type="submit" variant="primary" loading={test.isPending}>
              Test
            </Button>
          </div>
        </Form>
        {data && (
          <div role="status" className="flex flex-col gap-3 rounded-md border border-line p-3">
            <p className="flex flex-wrap items-center gap-2">
              <Badge {...(isOn && { tone: 'success' as const })}>
                {typeof data.result === 'string' ? data.result : isOn ? 'On' : 'Off'}
              </Badge>
              {data.reason_description ?? data.reason}
              {data.condition_index !== null && ` (condition ${data.condition_index + 1})`}
            </p>
            {data.payload !== null && data.payload !== undefined && (
              <CodeBlock label="Payload" code={typeof data.payload === 'string' ? data.payload : JSON.stringify(data.payload, null, 2)} />
            )}
            {Object.keys(data.person_properties).length > 0 && (
              <CodeBlock label="Properties that count" code={JSON.stringify(data.person_properties, null, 2)} />
            )}
          </div>
        )}
      </div>
    </Panel>
  )
}
