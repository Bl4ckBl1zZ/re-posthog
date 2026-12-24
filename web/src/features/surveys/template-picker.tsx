import { ChevronRight, SlidersHorizontal } from 'lucide-react'
import { useState } from 'react'

import { BackLink } from '@/components/back-link'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { SceneHeader } from '@/components/scene'
import { cx } from '@/lib/cx'

import { type Editor, WAY_BACK } from './routes'
import { BLANK, type Template, TEMPLATES } from './templates'

interface TemplatePickerProps {
  editor: Editor
  onEditor: (editor: Editor) => void
  onPick: (id: string) => void
}

/** The first step: something to start with. */
export function TemplatePicker({ editor, onEditor, onPick }: TemplatePickerProps) {
  const [showMore, setShowMore] = useState(false)
  const featured = TEMPLATES.filter((template) => template.featured)
  const others = TEMPLATES.filter((template) => !template.featured)
  return (
    <>
      <SceneHeader
        name="New survey"
        back={
          <BackLink to="/project/$teamId/surveys" memoryKey={WAY_BACK}>
            Surveys
          </BackLink>
        }
        actions={
          <Button icon={<SlidersHorizontal size={14} aria-hidden />} onClick={() => onEditor(editor === 'full' ? 'guided' : 'full')}>
            {editor === 'full' ? 'Use the guide' : 'Use the full editor'}
          </Button>
        }
      />
      <div className="mx-auto flex max-w-3xl flex-col gap-6 py-4">
        <div className="text-center">
          <h2 className="text-xl font-semibold">What do you want to find out?</h2>
          <p className="mt-1 text-muted">Pick a template. You can change all of it, and nobody sees it before you launch it.</p>
        </div>
        <ul aria-label="Featured templates" className="grid gap-3 sm:grid-cols-2">
          {featured.map((template) => (
            <li key={template.id}>
              <TemplateCard template={template} isLarge onPick={onPick} />
            </li>
          ))}
        </ul>
        <div className="flex flex-col gap-3">
          <button
            type="button"
            aria-expanded={showMore}
            onClick={() => setShowMore(!showMore)}
            className="flex items-center gap-1.5 self-start rounded-sm font-medium text-muted hover:text-text"
          >
            <ChevronRight size={14} aria-hidden className={cx('transition-transform', showMore && 'rotate-90')} />
            More templates ({others.length})
          </button>
          {showMore && (
            <ul aria-label="More templates" className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
              {others.map((template) => (
                <li key={template.id}>
                  <TemplateCard template={template} onPick={onPick} />
                </li>
              ))}
            </ul>
          )}
        </div>
        <p className="text-center text-muted">
          <button type="button" onClick={() => onPick(BLANK.id)} className="rounded-sm text-accent hover:underline">
            Or start with a blank survey
          </button>
        </p>
      </div>
    </>
  )
}

function TemplateCard({ template, isLarge = false, onPick }: { template: Template; isLarge?: boolean; onPick: (id: string) => void }) {
  const { id, title, description, icon: Icon, badge } = template
  return (
    <button
      type="button"
      onClick={() => onPick(id)}
      className={cx('flex h-full w-full items-start gap-3 rounded-lg border border-line bg-surface text-left hover:border-accent', isLarge ? 'p-4' : 'p-3')}
    >
      <span className={cx('flex shrink-0 items-center justify-center rounded-md bg-accent-soft text-accent', isLarge ? 'size-10' : 'size-8')}>
        <Icon size={isLarge ? 20 : 16} aria-hidden />
      </span>
      <span className="flex min-w-0 flex-col gap-0.5">
        <span className="flex flex-wrap items-center gap-2 font-semibold">
          {title}
          {badge && <Badge tone="info">{badge}</Badge>}
        </span>
        <span className={cx('text-muted', !isLarge && 'text-xs')}>{description}</span>
      </span>
    </button>
  )
}
