import { CircleCheck, TriangleAlert } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { plural } from '@/lib/format'

import { conditionsOf, describeSchedule } from './conditions'
import { type Draft, hasIntro, type Survey, toDraft, TYPES } from './model'
import { type Stage, SurveyPreview } from './preview'

interface Part {
  key: string
  title: string
  text: ReactNode
  rows?: [name: string, value: ReactNode][]
  /** Something to look at before the launch. */
  warning?: string | undefined
}

/** Conditions about people. The others are about places and times. */
const ABOUT_PEOPLE = new Set(['People', 'Feature flag', 'Not if they saw a survey'])

const YEAR = 365

/** What somebody should have read before the survey starts. */
export function partsOf(draft: Draft, flag: Survey['linked_flag']): Part[] {
  const isHosted = draft.type === 'external_survey'
  const rows = conditionsOf(draft, flag)
  const people = rows.filter(([name]) => ABOUT_PEOPLE.has(name))
  const places = rows.filter(([name]) => !ABOUT_PEOPLE.has(name))
  const { questions } = draft
  const blank = questions.flatMap(({ question }, index) => (question.trim() === '' ? [index + 1] : []))
  const limit = draft.responses_limit
  const spread = draft.response_sampling_limit
  const runs = (draft.iteration_count ?? 0) * (draft.iteration_frequency_days ?? 0)
  return [
    {
      key: 'who',
      title: 'Who sees it',
      text: isHosted ? 'Anybody with the link.' : people.length === 0 ? 'Everybody. There are no conditions on people.' : 'People for whom all of this is true:',
      rows: people,
    },
    {
      key: 'when',
      title: 'Where and when',
      text: isHosted
        ? 'On a page of its own, as soon as somebody opens the link.'
        : draft.type === 'api'
          ? 'Your own code shows it, wherever it asks for surveys.'
          : draft.type === 'widget'
            ? places.length === 0
              ? 'On every page, when somebody clicks on the feedback button.'
              : 'When somebody clicks on the feedback button, and all of this fits:'
            : places.length === 0
              ? 'On every page, as soon as it is loaded.'
              : 'When all of this fits:',
      rows: places,
      // A wait alone does not limit where it shows.
      warning:
        draft.type === 'popover' && places.every(([name]) => name === 'Wait')
          ? 'It opens on every page. Add an address or an event to choose a better place.'
          : undefined,
    },
    {
      key: 'often',
      title: 'How often',
      text: [
        !isHosted && `${describeSchedule(draft)}.`,
        limit !== null && `Stops after ${plural(limit, 'response')}.`,
        spread !== null && `Collects ${plural(spread, 'response')} every ${plural(draft.response_sampling_interval ?? 1, draft.response_sampling_interval_type ?? 'week')}.`,
        isHosted && limit === null && spread === null && 'There is no limit of responses.',
      ]
        .filter((sentence) => sentence !== false)
        .join(' '),
      warning: draft.schedule === 'recurring' && !draft.repeat_until_stopped && runs > YEAR ? `It repeats for ${plural(Math.round(runs / YEAR), 'year')}. Fewer repeats end it sooner.` : undefined,
    },
    {
      key: 'what',
      title: 'What they see',
      text: `${plural(questions.length, 'question')}, ${draft.type === 'api' ? 'shown by your own code' : `as ${TYPES[draft.type].toLowerCase()}`}.`,
      warning:
        questions.length === 0 ? 'It has no question yet.' : blank.length > 0 ? `${blank.length === 1 ? 'Question' : 'Questions'} ${blank.join(', ')} ${blank.length === 1 ? 'has' : 'have'} no text.` : undefined,
    },
  ]
}

/** In the place of results: what will happen, what it looks like, and the button to launch it. */
export function DraftReview({ survey, onLaunch }: { survey: Survey; onLaunch: () => void }) {
  const teamId = useTeamId()
  const draft = toDraft(survey)
  const [stage, setStage] = useState<Stage>(hasIntro(draft.appearance) ? 'intro' : 0)
  const parts = partsOf(draft, survey.linked_flag)
  const warnings = parts.filter(({ warning }) => warning !== undefined).length
  return (
    <div className="mx-auto grid w-full max-w-300 items-start gap-4 lg:grid-cols-[minmax(0,1fr)_24rem]">
      <div className="flex min-w-0 flex-col gap-3">
        {parts.map(({ key, title, text, rows = [], warning }) => (
          <section key={key} aria-label={title} className="flex flex-col gap-2 rounded-lg border border-line bg-surface p-4">
            <h2 className="flex items-center gap-2 font-semibold">
              {warning === undefined ? <CircleCheck size={18} className="text-success" aria-hidden /> : <TriangleAlert size={18} className="text-warning" aria-hidden />}
              {title}
            </h2>
            <p>{text}</p>
            {rows.length > 0 && (
              <dl className="grid gap-x-4 gap-y-1.5 sm:grid-cols-[10rem_minmax(0,1fr)]">
                {rows.map(([name, value]) => (
                  <div key={name} className="sm:col-span-2 sm:grid sm:grid-cols-subgrid">
                    <dt className="text-muted">{name}</dt>
                    <dd className="wrap-anywhere">{value}</dd>
                  </div>
                ))}
              </dl>
            )}
            {warning !== undefined && <Banner tone="warning">{warning}</Banner>}
          </section>
        ))}
        <div className="sticky bottom-4 z-10 flex flex-wrap items-center gap-3 rounded-lg border border-line bg-surface p-4 shadow-popup">
          <div className="flex min-w-48 flex-1 flex-col items-start gap-1">
            <p className="font-semibold">Ready to launch</p>
            <p className="flex flex-wrap gap-1">
              <Badge tone="success">{parts.length - warnings} fine</Badge>
              {warnings > 0 && <Badge tone="warning">{warnings} to check</Badge>}
            </p>
          </div>
          <LinkButton to="/project/$teamId/surveys/$surveyId/edit" params={{ teamId, surveyId: survey.id }}>
            Change it
          </LinkButton>
          <Button variant="primary" onClick={onLaunch}>
            Launch survey
          </Button>
        </div>
      </div>
      {draft.type !== 'api' && (
        <div className="max-lg:order-first lg:sticky lg:top-20">
          <SurveyPreview survey={draft} language={null} index={stage} onIndexChange={setStage} />
        </div>
      )}
    </div>
  )
}
