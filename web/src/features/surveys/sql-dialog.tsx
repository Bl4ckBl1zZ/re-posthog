import { ExternalLink } from 'lucide-react'

import { useCurrentProject } from '@/app/session'
import { AppLink } from '@/components/app-link'
import { CodeBlock } from '@/components/code-block'
import { Dialog } from '@/components/dialog'
import { newInsightLink } from '@/features/insights/links'

import type { Survey } from './model'

const quoted = (text: string) => `'${text.replaceAll('\\', '\\\\').replaceAll("'", "\\'")}'`

/** One row for each response. With `only`, just the answers to the question at this place. */
export function sqlOf(survey: Pick<Survey, 'id' | 'questions' | 'start_date' | 'created_at'>, only?: number): string {
  const all = (survey.questions ?? []).map((question, index) => {
    const id = question.id === undefined ? '' : `, ${quoted(question.id)}`
    const isList = question.type === 'multiple_choice' && id !== ''
    return { index, answer: `getSurveyResponse(${index}${id}${isList ? ', true' : ''})` }
  })
  const wanted = all.filter(({ index }) => only === undefined || index === only)
  const start = (survey.start_date ?? survey.created_at).slice(0, 10)
  return `SELECT
  timestamp,
  person.properties.email AS email,
  distinct_id${wanted.map(({ index, answer }) => `,\n  ${answer} AS answer_${index + 1}`).join('')}
FROM events
WHERE event = 'survey sent'
  AND properties.$survey_id = ${quoted(survey.id)}
  AND timestamp >= ${quoted(start)}
  AND uniqueSurveySubmissionsFilter(${quoted(survey.id)})
ORDER BY timestamp DESC
LIMIT 100`
}

/** The answers as SQL, to copy or to go on with in the editor. */
export function SqlDialog({ survey, open, onClose }: { survey: Survey; open: boolean; onClose: () => void }) {
  return (
    <Dialog
      size="lg"
      title="Responses with SQL"
      description="One row for each response. The filters of the results are not in these queries."
      open={open}
      onOpenChange={(next) => !next && onClose()}
    >
      <div className="flex flex-col gap-6">
        <Query title="All questions" name={survey.name} sql={sqlOf(survey)} />
        {(survey.questions ?? []).map((question, index) => (
          <Query key={question.id ?? index} title={`${index + 1}. ${question.question}`} name={question.question} sql={sqlOf(survey, index)} />
        ))}
      </div>
    </Dialog>
  )
}

function Query({ title, name, sql }: { title: string; name: string; sql: string }) {
  const { team } = useCurrentProject()
  return (
    <section aria-label={title} className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-3">
        <h3 className="min-w-0 flex-1 font-semibold wrap-anywhere">{title}</h3>
        <AppLink
          href={newInsightLink(team.id, { kind: 'HogQLQuery', query: sql }, { name })}
          className="inline-flex items-center gap-1.5 rounded-sm text-accent hover:underline"
        >
          <ExternalLink size={14} aria-hidden />
          Open in SQL editor
        </AppLink>
      </div>
      <CodeBlock code={sql} />
    </section>
  )
}
