import { ChevronRight, Workflow } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Dialog } from '@/components/dialog'
import { SceneHeader } from '@/components/scene'
import { cx } from '@/lib/cx'

import type { EditorProps } from './editor-page'
import { DetailsEditor, LimitsEditor, RepeatEditor, TranslationsEditor } from './editor-parts'
import { SurveyFlow } from './flow'
import { BehaviourEditor, IntroEditor, LookEditor, ModeEditor, ThanksEditor } from './look-editor'
import { statusOf } from './model'
import { type Stage, SurveyPreview } from './preview'
import { QuestionsEditor } from './question-editor'
import { TargetingEditor } from './targeting-editor'

/** All options at once, in parts that open and close. */
export function FullEditor(props: EditorProps) {
  const { draft, onEdit, survey, isDirty, isSaving, error, onSave, onLaunch, onEditor, onBack } = props
  const [stage, setStage] = useState<Stage>(0)
  const [language, setLanguage] = useState<string | null>(null)
  const [showFlow, setShowFlow] = useState(false)
  const isDraft = survey === null || statusOf(survey) === 'draft'
  const isNamed = draft.name.trim() !== ''
  const part = { draft, onEdit }
  const isHosted = draft.type === 'external_survey'
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault()
        if (isNamed && !isSaving) onSave()
      }}
    >
      <SceneHeader
        name={survey ? `Edit ${survey.name}` : 'New survey'}
        actions={
          <>
            <Button variant="ghost" onClick={() => onEditor('guided')}>
              Use the guide
            </Button>
            <Button onClick={onBack}>Cancel</Button>
            <Button type="submit" variant={isDraft ? 'secondary' : 'primary'} loading={isSaving} disabled={!isNamed || (survey !== null && !isDirty)}>
              {isDraft ? 'Save as draft' : 'Save'}
            </Button>
            {isDraft && (
              <Button variant="primary" disabled={!isNamed} loading={isSaving} onClick={onLaunch}>
                Save and launch
              </Button>
            )}
          </>
        }
      />
      {error && (
        <div className="mb-4">
          <Banner tone="danger">{error.message}</Banner>
        </div>
      )}
      <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_22rem]">
        <div className="flex min-w-0 flex-col gap-3">
          <Part title="Survey" isOpen>
            <DetailsEditor {...part} />
          </Part>
          <Part title="Presentation" isOpen>
            <ModeEditor {...part} />
          </Part>
          <Part
            title="Steps"
            isOpen
            actions={
              <Button size="sm" variant="ghost" icon={<Workflow size={14} aria-hidden />} onClick={() => setShowFlow(true)}>
                Show the flow
              </Button>
            }
          >
            <div className="flex flex-col gap-5">
              <IntroEditor {...part} />
              <QuestionsEditor
                questions={draft.questions}
                onChange={(questions) => onEdit({ questions })}
                selected={typeof stage === 'number' ? stage : null}
                onSelect={setStage}
              />
              <ThanksEditor {...part} />
            </div>
          </Part>
          {draft.type !== 'api' && (
            <Part title="Customization">
              <LookEditor
                type={draft.type}
                appearance={draft.appearance}
                onEdit={(change) => onEdit({ appearance: { ...draft.appearance, ...change } })}
              />
            </Part>
          )}
          <Part title="Behaviour">
            <BehaviourEditor {...part} />
          </Part>
          {!isHosted && (
            <Part title="Display conditions" isOpen={survey !== null}>
              <div className="flex flex-col gap-6">
                <TargetingEditor {...part} linkedFlag={survey?.linked_flag ?? null} />
                <RepeatEditor {...part} />
              </div>
            </Part>
          )}
          <Part title="Completion conditions">
            <LimitsEditor {...part} />
          </Part>
          <Part title="Translations">
            <TranslationsEditor {...part} language={language} onLanguageChange={setLanguage} />
          </Part>
        </div>
        <div className="order-first lg:sticky lg:top-16 lg:order-none">
          <SurveyPreview survey={draft} language={language} index={stage} onIndexChange={setStage} />
        </div>
      </div>
      <Dialog open={showFlow} onOpenChange={setShowFlow} size="lg" title="Flow of the survey" description="Where each answer leads. A click on a question opens it.">
        <SurveyFlow
          draft={draft}
          onSelect={(index) => {
            setStage(index)
            setShowFlow(false)
          }}
        />
      </Dialog>
    </form>
  )
}

/** One part that opens and closes. What is in it stays as it was typed. */
function Part({ title, isOpen = false, actions, children }: { title: string; isOpen?: boolean; actions?: ReactNode; children: ReactNode }) {
  const [open, setOpen] = useState(isOpen)
  return (
    <section aria-label={title} className="min-w-0 rounded-lg border border-line bg-surface">
      <div className="flex min-h-11 items-center gap-2 pr-3">
        <h2 className="flex min-w-0 flex-1">
          <button
            type="button"
            aria-expanded={open}
            onClick={() => setOpen(!open)}
            className="flex h-11 min-w-0 flex-1 items-center gap-2 rounded-md px-3 text-left font-semibold outline-offset-[-2px]"
          >
            <ChevronRight size={14} aria-hidden className={cx('shrink-0 text-muted transition-transform', open && 'rotate-90')} />
            {title}
          </button>
        </h2>
        {actions}
      </div>
      {open && <div className="border-t border-line p-4">{children}</div>}
    </section>
  )
}
