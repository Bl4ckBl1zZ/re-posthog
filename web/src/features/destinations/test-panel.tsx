import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { Field, TextArea } from '@/components/field'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'

import { type DestinationFilters, getSample, type Inputs, type Mapping, type TestEvent, testDestination, type TestResult } from './api'
import { completeFilters } from './filters'

interface Contents {
  inputs: Inputs
  mappings: Mapping[]
}

interface TestPanelProps {
  id: string | undefined
  templateId: string
  filters: DestinationFilters
  /** What stands in the form, saved or not. `null` if it has mistakes, which are shown then. */
  read: () => Contents | null
}

const show = (event: TestEvent) => JSON.stringify(event, null, 2)

/** Only what the server can read. Says in words what is wrong. */
export function readEvent(text: string): TestEvent {
  let event: Partial<TestEvent> | null
  try {
    event = JSON.parse(text) as Partial<TestEvent> | null
  } catch {
    throw new Error('The event is not valid JSON.')
  }
  if (typeof event !== 'object' || event === null || typeof event.event !== 'string' || event.event === '') throw new Error('The event needs a name in “event”.')
  return { ...event, event: event.event, distinct_id: event.distinct_id ?? '', properties: event.properties ?? {}, person: { ...event.person, properties: event.person?.properties ?? {} } }
}

/** Sends one event that people can see and change first. */
export function TestPanel({ id, templateId, filters, read }: TestPanelProps) {
  const teamId = useTeamId()
  /** The event as JSON, or `null` as long as nobody has started. */
  const [text, setText] = useState<string | null>(null)
  const [skip, setSkip] = useState(0)
  const [isReal, setReal] = useState(true)
  const sample = useMutation({
    mutationFn: (next: number) => getSample(teamId, completeFilters(filters), next),
    onSuccess: ({ event }, next) => {
      setText(show(event))
      setSkip(next)
      test.reset()
    },
  })
  const test = useMutation({
    mutationFn: ({ event, ...contents }: Contents & { event: string }) =>
      testDestination(teamId, { template_id: templateId, ...contents, filters: completeFilters(filters), event: readEvent(event), pretend: !isReal, ...(id !== undefined && { id }) }),
  })
  const run = () => {
    const contents = read()
    if (contents && text !== null) test.mutate({ ...contents, event: text })
  }
  const isOpen = text !== null || sample.isPending || sample.error !== null
  return (
    <section aria-label="Testing" className="rounded-lg border border-line bg-surface p-4">
      <div className="flex flex-wrap items-center gap-2">
        <div className="min-w-0 flex-1 basis-48">
          <h2 className="text-base font-semibold">Testing</h2>
          {!isOpen && <p className="text-muted">Try it with an event of yours, before or after saving.</p>}
        </div>
        {isOpen ? (
          <Button
            size="sm"
            onClick={() => {
              setText(null)
              sample.reset()
              test.reset()
            }}
          >
            Close
          </Button>
        ) : (
          <Button size="sm" onClick={() => sample.mutate(0)}>
            Start testing
          </Button>
        )}
      </div>
      {isOpen && (
        <div className="mt-3 flex flex-col gap-3">
          {sample.error && <ErrorState error={sample.error} onRetry={() => sample.mutate(skip)} />}
          {text === null && sample.isPending && <LoadingState />}
          {text !== null && (
            <>
              <Field
                label="Event to test with"
                hint={sample.data?.is_example ? 'No event of the last days fits the filters, so this one is made up.' : 'An event of yours that fits the filters. Change it as you like: nothing is stored.'}
              >
                <TextArea mono rows={12} value={text} onChange={(event) => setText(event.target.value)} spellCheck={false} />
              </Field>
              <Switch label="Make real HTTP requests" hint={isReal ? 'The other service gets the message.' : 'Nothing leaves this server. You see what would be sent.'} checked={isReal} onChange={setReal} />
              <div className="flex flex-wrap gap-2">
                <Button variant="primary" loading={test.isPending} onClick={run}>
                  Send a test
                </Button>
                <Button loading={sample.isPending} onClick={() => sample.mutate(skip + 1)} disabledReason={sample.data?.is_example ? 'There is no other one.' : undefined}>
                  Load another event
                </Button>
              </div>
            </>
          )}
          {test.error && <Banner tone="danger">{test.error.message}</Banner>}
          {test.data && <Answer result={test.data} onClear={test.reset} />}
        </div>
      )}
    </section>
  )
}

function Answer({ result, onClear }: { result: TestResult; onClear: () => void }) {
  const { ok, error, is_skipped: isSkipped, is_pretended: isPretended, request, answer, status_code: status } = result
  const [tone, title] = isSkipped
    ? (['warning', `“${result.event}” does not fit the filters, so it would not be sent.`] as const)
    : !ok
      ? (['danger', `It did not work with “${result.event}”. ${error ?? ''}`] as const)
      : isPretended
        ? (['info', `“${result.event}” fits, and this would be sent.`] as const)
        : (['success', `It worked with “${result.event}”.`] as const)
  return (
    <div className="flex flex-col gap-3">
      <Banner tone={tone}>
        <span className="flex flex-wrap items-center gap-2">
          <span className="min-w-0 flex-1 wrap-anywhere">{title}</span>
          <Button size="sm" onClick={onClear}>
            Clear test result
          </Button>
        </span>
      </Banner>
      {request && (
        <section aria-label="What was sent">
          <h3 className="mb-1 font-medium">{isPretended || isSkipped ? 'What would be sent' : 'What was sent'}</h3>
          <CodeBlock
            label="Request"
            code={[`${request.method ?? 'Mail to'} ${request.to}`, ...request.headers.map(([name, value]) => `${name}: ${value}`), '', request.body].join('\n')}
          />
        </section>
      )}
      {(answer !== '' || status !== null) && (
        <section aria-label="Answer">
          <h3 className="mb-1 font-medium">Answer{status !== null && ` with status ${status}`}</h3>
          {answer !== '' && <CodeBlock label="Answer" code={answer} />}
        </section>
      )}
    </div>
  )
}
