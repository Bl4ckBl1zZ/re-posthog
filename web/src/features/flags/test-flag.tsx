import { useQuery } from '@tanstack/react-query'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { Combobox } from '@/components/combobox'
import { Field, Input } from '@/components/field'
import { describeFilter } from '@/components/property-filter'
import { useGroupTypes } from '@/components/property-filter/api'
import { type Person, personChoicesQuery, personOfIdQuery } from '@/features/persons/api'
import { cx } from '@/lib/cx'
import { useSettled } from '@/lib/use-settled'
import { fromLocalInput, toLocalInput } from '@/lib/zoned'

import { type FeatureFlag, testFlag, type TestResult } from './api'
import { useAudiences } from './conditions'
import { JsonField, jsonProblem } from './json-field'
import { groupOf, summarizeCondition } from './model'

/** Somebody with thousands of ids would cost as many calls. */
const MOST_IDS = 50

interface Tested {
  id: string
  result: TestResult | null
  error: string | null
}

const isOn = ({ result }: TestResult) => result !== false
const wordsOf = ({ result }: TestResult) => (result === true ? 'Enabled' : result === false ? 'Disabled' : result)

function readGroups(text: string): Record<string, string> | null {
  if (text.trim() === '') return {}
  if (jsonProblem(text) !== undefined) return null
  const value: unknown = JSON.parse(text)
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return null
  return Object.fromEntries(Object.entries(value).map(([type, key]) => [type, String(key)]))
}

/** Asks the server what one person gets, now or at a time in the past, and why. */
export function FlagTest({ flag }: { flag: FeatureFlag }) {
  const { team } = useCurrentProject()
  const [search, setSearch] = useState('')
  const settled = useSettled(search)
  const [chosen, setChosen] = useState<{ id: string; label: string } | null>(null)
  const [when, setWhen] = useState('')
  const [groups, setGroups] = useState('')
  const [selected, setSelected] = useState<string | null>(null)
  const choices = useQuery(personChoicesQuery(team.id, settled))
  // Up to ten ids come with the list. The person alone has all of them.
  const whole = useQuery({ ...personOfIdQuery(team.id, chosen?.id ?? ''), enabled: chosen !== null })
  const types = useGroupTypes(team.id)
  const ids = chosen === null ? [] : [chosen.id, ...(whole.data?.distinct_ids ?? []).filter((id) => id !== chosen.id)].slice(0, MOST_IDS)
  const test = useMutation({
    mutationFn: async (input: { ids: string[]; groups: Record<string, string>; timestamp?: string }) => {
      const { ids: all, ...rest } = input
      const tested: Tested[] = []
      // One after the other, so a person with many ids does not take the server for itself.
      for (const id of all) {
        try {
          tested.push({ id, result: await testFlag(team.id, flag.id, { distinct_id: id, ...rest }), error: null })
        } catch (error) {
          if (all.length === 1) throw error
          tested.push({ id, result: null, error: error instanceof Error ? error.message : 'Evaluation failed' })
        }
      }
      return { tested, isPast: rest.timestamp !== undefined }
    },
    onSuccess: () => setSelected(null),
  })
  const readable = readGroups(groups)
  const options = (choices.data?.results ?? []).flatMap((person: Person) => {
    const [first] = person.distinct_ids
    return first === undefined ? [] : [{ value: first, label: person.name, description: person.name === first ? '' : first }]
  })
  const typed = settled.trim()
  // An id that no person has yet can be tested too.
  if (typed !== '' && !options.some(({ value }) => value === typed)) options.push({ value: typed, label: typed, description: 'Use this distinct ID' })
  const submit = () =>
    readable && test.mutate({ ids, groups: readable, ...(when !== '' && { timestamp: fromLocalInput(when, team.timezone).toISOString() }) })
  const clear = () => {
    setChosen(null)
    setSearch('')
    setWhen('')
    setGroups('')
    test.reset()
  }
  const example = types.data?.[0]?.group_type ?? 'organization'
  return (
    <div className="flex flex-col gap-4">
      <div>
        <h2 className="text-base font-semibold">Test flag evaluation</h2>
        <p className="text-muted">
          Test how this feature flag evaluates for a specific user, optionally at a historical timestamp. Provides detailed explanations of why the
          flag matched or didn't match.
        </p>
      </div>
      {(flag.filters?.groups ?? []).length === 0 && <Banner tone="warning">This flag has no condition sets, so nobody gets it.</Banner>}
      <div className="grid items-start gap-4 lg:grid-cols-[22rem_1fr]">
        <form
          noValidate
          aria-label="Test parameters"
          className="flex flex-col gap-4 rounded-lg border border-line bg-surface p-4"
          onSubmit={(event) => {
            event.preventDefault()
            if (ids.length > 0) submit()
          }}
        >
          <h3 className="font-semibold">Test parameters</h3>
          <Field label="Select person" hint="Search for a person by name, email, or distinct ID.">
            <Combobox
              aria-label="Select person"
              placeholder="Search for a person…"
              options={options}
              value={chosen?.id ?? null}
              {...(chosen && { valueLabel: chosen.label })}
              onSearch={setSearch}
              loading={choices.isFetching || search !== settled}
              onChange={(id, { label }) => {
                setChosen({ id, label })
                test.reset()
              }}
            />
          </Field>
          {chosen &&
            (ids.length > 1 ? (
              <Banner tone="warning">
                This person has {whole.data?.distinct_ids.length ?? ids.length} merged distinct IDs. Rollout and variant assignment are computed by
                hashing the distinct ID, so the result can differ depending on which one is used. Testing evaluates{' '}
                {ids.length === MOST_IDS ? `the first ${MOST_IDS}` : 'all of them'} at once so you can compare them.
              </Banner>
            ) : (
              <p className="wrap-anywhere">
                <strong>Distinct ID:</strong> <code>{chosen.id}</code>
              </p>
            ))}
          <Field
            label="Historical timestamp (optional)"
            hint={`Uses the person properties and the flag conditions as they were at this time (${team.timezone}).`}
          >
            <Input type="datetime-local" max={toLocalInput(new Date(), team.timezone)} value={when} onValueChange={setWhen} />
          </Field>
          <JsonField
            label="Groups (optional)"
            placeholder={`{"${example}": "key"}`}
            hint="Groups for group-based feature flags in JSON format."
            value={groups}
            onChange={setGroups}
            error={readable === null && jsonProblem(groups) === undefined ? 'This must be an object, with the key of a group for each group type.' : undefined}
          />
          <div className="flex gap-2">
            <Button
              type="submit"
              variant="primary"
              loading={test.isPending || (chosen !== null && whole.isPending)}
              disabledReason={chosen === null ? 'Please select a person' : readable === null ? 'Fix the groups first' : undefined}
            >
              {ids.length > 1 ? `Test all ${ids.length} distinct IDs` : 'Test evaluation'}
            </Button>
            <Button onClick={clear} disabled={test.isPending}>
              Clear
            </Button>
          </div>
          {test.error && (
            <Banner tone="danger">
              <p className="font-medium">Test evaluation failed</p>
              <p>{test.error.message}</p>
            </Banner>
          )}
        </form>
        <div className="flex min-w-0 flex-col gap-4 rounded-lg border border-line bg-surface p-4" aria-live="polite">
          {test.data ? (
            <Results flag={flag} {...test.data} selected={selected} onSelect={setSelected} />
          ) : (
            <div className="flex flex-col items-center gap-1 px-4 py-16 text-center text-muted">
              <p className="font-medium">No evaluation analysis yet</p>
              <p>Run a test evaluation to see condition analysis and person properties here</p>
            </div>
          )}
        </div>
      </div>
    </div>
  )
}

function ResultValue({ result }: { result: TestResult }) {
  return <Badge tone={isOn(result) ? 'success' : 'danger'}>{wordsOf(result)}</Badge>
}

interface ResultsProps {
  flag: FeatureFlag
  tested: Tested[]
  isPast: boolean
  selected: string | null
  onSelect: (id: string) => void
}

function Results({ flag, tested, isPast, selected, onSelect }: ResultsProps) {
  const active = tested.find(({ id }) => id === selected) ?? tested[0]
  const answers = new Set(tested.flatMap(({ result }) => (result ? [String(result.result)] : [])))
  return (
    <>
      {tested.length > 1 && (
        <section className="flex flex-col gap-2">
          <h3 className="font-semibold">Results by distinct ID</h3>
          {answers.size > 1 && (
            <Banner tone="warning">
              These merged distinct IDs bucket to different results. The distinct ID of the incoming request decides, so front-end and back-end
              calls can land on different variants for the same person.
            </Banner>
          )}
          <table className="w-full text-left">
            <thead className="text-xs text-muted">
              <tr>
                <th className="px-2 py-1 font-medium">Distinct ID</th>
                <th className="px-2 py-1 font-medium">Flag result</th>
              </tr>
            </thead>
            <tbody>
              {tested.map((one) => (
                <tr key={one.id} className={cx('border-t border-line', one === active && 'bg-accent-soft')}>
                  <td className="px-2 py-1">
                    <button type="button" aria-pressed={one === active} className="font-mono text-xs hover:underline wrap-anywhere" onClick={() => onSelect(one.id)}>
                      {one.id}
                    </button>
                  </td>
                  <td className="px-2 py-1">{one.result ? <ResultValue result={one.result} /> : <span className="text-danger">Evaluation failed</span>}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </section>
      )}
      {active?.result ? (
        <Analysis flag={flag} id={active.id} result={active.result} isPast={isPast} title={tested.length > 1 ? 'Details for selected distinct ID' : 'Evaluation result'} />
      ) : (
        <Banner tone="danger">This distinct ID's evaluation failed: {active?.error}</Banner>
      )}
    </>
  )
}

const REASONS: Record<string, { label: string; tone?: 'success' | 'warning'; text: string }> = {
  condition_match: { label: 'Matched', tone: 'success', text: 'The person fits this condition and is within its rollout.' },
  out_of_rollout_bound: { label: 'Out of rollout', tone: 'warning', text: 'The person fits this condition, but is not within its rollout percentage.' },
  no_condition_match: { label: 'Not matched', text: 'The person does not fit all properties of this condition.' },
  no_group_type: { label: 'No group', text: 'This condition is about a group, and no key of such a group was given.' },
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-1">
      <span className="font-medium">{label}</span>
      <div>{children}</div>
    </div>
  )
}

function Analysis({ flag, id, result, isPast, title }: { flag: FeatureFlag; id: string; result: TestResult; isPast: boolean; title: string }) {
  const { team } = useCurrentProject()
  const audienceOf = useAudiences(team.id)
  const groupType = flag.filters?.aggregation_group_type_index ?? null
  const properties = Object.entries(result.person_properties).toSorted(([a], [b]) => a.localeCompare(b))
  return (
    <section className="flex flex-col gap-4">
      <h3 className="font-semibold">{title}</h3>
      <div role="status" className="flex flex-col gap-3">
        <Row label="Flag result">
          <ResultValue result={result} />
        </Row>
        <Banner>{result.reason_description ?? result.reason}</Banner>
        <Row label="Bucketed using distinct ID">
          <code className="wrap-anywhere">{id}</code>
        </Row>
      </div>
      {isPast && (
        <Banner>
          <strong>Historical evaluation:</strong> Both flag conditions and person properties reflect their state at the specified timestamp, not
          current values.
        </Banner>
      )}
      {result.payload !== null && result.payload !== undefined && (
        <CodeBlock label="Payload" code={typeof result.payload === 'string' ? result.payload : JSON.stringify(result.payload, null, 2)} />
      )}
      <div className="grid items-start gap-4 xl:grid-cols-5">
        {(result.conditions ?? []).length > 0 && (
          <div className="flex flex-col gap-2 xl:col-span-2">
            <span className="font-medium">Condition analysis</span>
            <ul className="flex flex-col gap-2">
              {result.conditions?.map(({ index, reason, condition, matches }) => {
                const known = REASONS[reason]
                const share = condition.rollout_percentage ?? 100
                return (
                  <li
                    key={index}
                    className={cx('flex flex-col gap-1 rounded-md border p-3', index === result.condition_index ? 'border-accent' : 'border-line')}
                  >
                    <span className="flex flex-wrap items-center gap-2">
                      <strong>Condition #{index + 1}</strong>
                      <Badge {...(known?.tone && { tone: known.tone })}>{known?.label ?? reason}</Badge>
                      {share < 100 && <span className="text-xs text-muted">{share}%</span>}
                    </span>
                    <span className="text-muted wrap-anywhere">{summarizeCondition(condition, audienceOf(groupOf(condition, groupType)))}</span>
                    <span className="text-xs text-muted">{known?.text}</span>
                    {condition.properties.length > 0 && (
                      <ul className="flex flex-col gap-0.5 text-xs">
                        {condition.properties.map((property, place) => {
                          const match = matches[place]
                          return (
                            <li key={place} className="wrap-anywhere">
                              {match === true ? '✓ Fits' : match === false ? '✗ Does not fit' : '? Not known'}: {describeFilter(property)}
                            </li>
                          )
                        })}
                      </ul>
                    )}
                  </li>
                )
              })}
            </ul>
          </div>
        )}
        <div className={cx('flex min-w-0 flex-col gap-2', (result.conditions ?? []).length > 0 ? 'xl:col-span-3' : 'xl:col-span-5')}>
          <span className="font-medium">Person properties {isPast ? 'at evaluation time' : '(current)'}</span>
          {properties.length === 0 ? (
            <p className="text-muted">The flag uses no property that this person has.</p>
          ) : (
            <dl className="overflow-hidden rounded-md border border-line">
              {properties.map(([key, value]) => (
                <div key={key} className="grid grid-cols-2 gap-2 border-b border-line px-2.5 py-1.5 last:border-b-0">
                  <dt className="wrap-anywhere">{key}</dt>
                  <dd className="font-mono text-xs leading-5 wrap-anywhere">{typeof value === 'string' ? value : JSON.stringify(value)}</dd>
                </div>
              ))}
            </dl>
          )}
          <p className="text-xs text-muted">Only the properties that the flag uses.</p>
        </div>
      </div>
    </section>
  )
}
