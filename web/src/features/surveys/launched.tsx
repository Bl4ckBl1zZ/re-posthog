import { CircleCheck } from 'lucide-react'

import { useCurrentProject } from '@/app/session'
import { Button, LinkButton } from '@/components/button'
import { CopyField } from '@/components/code-block'
import { AlertButton } from '@/features/alerts/alert-button'

import { publicUrl, type Survey } from './model'

/** After the launch: the link of a hosted page, and what to do next. */
export function Launched({ survey }: { survey: Survey }) {
  const { team } = useCurrentProject()
  const isHosted = survey.type === 'external_survey'
  return (
    <div className="mx-auto flex max-w-lg flex-col items-center gap-5 py-16 text-center">
      <title>{`${survey.name} · Analytics`}</title>
      <CircleCheck size={40} className="text-success" aria-hidden />
      <div>
        <h1 className="text-xl font-semibold">Your survey is live</h1>
        <p className="mt-1 text-muted">
          {isHosted ? 'Everybody with this link can answer it.' : 'People see it as soon as its conditions fit. Answers are here a few seconds after they are given.'}
        </p>
      </div>
      {isHosted && (
        <div className="w-full">
          <CopyField value={publicUrl(survey.id)} label="Link of the survey" />
        </div>
      )}
      <div className="flex flex-wrap justify-center gap-2">
        <AlertButton
          source="surveys"
          filter={{ survey: survey.id }}
          render={(open) => <Button onClick={open}>Tell me about new answers</Button>}
        />
        <LinkButton to="/project/$teamId/surveys/$surveyId" params={{ teamId: team.id, surveyId: survey.id }} variant="primary">
          View survey
        </LinkButton>
      </div>
    </div>
  )
}
