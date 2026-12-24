import { useQuery } from '@tanstack/react-query'
import { ChevronRight } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { Switch } from '@/components/switch'
import { cx } from '@/lib/cx'
import { plural } from '@/lib/format'

import { type CodeContext, type Exception, type Frame, framesQuery } from './api'

/** What apps sent, so any part can be missing. */
export function readExceptions(properties: Record<string, unknown>): Exception[] {
  const list = properties.$exception_list
  if (!Array.isArray(list)) return []
  return list
    .filter((item): item is Partial<Exception> => typeof item === 'object' && item !== null)
    .map((item) => ({ ...item, type: String(item.type ?? 'Error'), value: String(item.value ?? '') }))
}

/** The place of the error comes last from the SDKs, and first here. */
export const framesOf = ({ stacktrace }: Exception): Frame[] =>
  Array.isArray(stacktrace?.frames) ? stacktrace.frames.toReversed() : []

export const placeOf = ({ source, module, line, column }: Frame) =>
  [source ?? module ?? 'unknown', line, line === undefined ? undefined : column]
    .filter((part) => part !== undefined)
    .join(':')
export const nameOf = (frame: Frame) => frame.resolved_name || frame.mangled_name || '<anonymous>'

export function stackText(exceptions: readonly Exception[]): string {
  return exceptions
    .map((exception, index) => {
      const title = `${index > 0 ? 'Caused by: ' : ''}${exception.type}: ${exception.value}`
      return [title, ...framesOf(exception).map((frame) => `    at ${nameOf(frame)} (${placeOf(frame)})`)].join('\n')
    })
    .join('\n')
}

const SHOW_ALL = 'errors.library-frames'

function remembersAll(): boolean {
  try {
    return localStorage.getItem(SHOW_ALL) === 'true'
  } catch {
    return false
  }
}

export function StackTrace({ exceptions }: { exceptions: readonly Exception[] }) {
  const [showAll, setAll] = useState(remembersAll)
  const setShowAll = (next: boolean) => {
    setAll(next)
    try {
      localStorage.setItem(SHOW_ALL, String(next))
    } catch {
      // It lasts until the page is closed.
    }
  }
  const all = exceptions.flatMap(framesOf)
  const ids = [...new Set(all.map(({ raw_id }) => raw_id).filter(Boolean))]
  const contexts = useQuery(framesQuery(useTeamId(), ids)).data
  const hasLibraries = all.some(({ in_app }) => !in_app) && all.some(({ in_app }) => in_app)
  if (exceptions.length === 0) return <p className="p-4 text-muted">This event has no stack trace.</p>
  return (
    <div className="flex flex-col">
      {hasLibraries && (
        <div className="border-b border-line px-4 py-2">
          <Switch label="Show frames of libraries" checked={showAll} onChange={setShowAll} />
        </div>
      )}
      {exceptions.map((exception, index) => (
        <section key={index} aria-label={exception.type} className="border-b border-line last:border-b-0">
          <div className="px-4 py-3">
            {index > 0 && <p className="text-xs text-muted">Caused by</p>}
            <h2 className="font-semibold wrap-anywhere">
              {exception.type}{' '}
              {exception.mechanism?.handled === false && <Badge tone="danger">Unhandled</Badge>}
            </h2>
            <p className="wrap-anywhere text-muted">{exception.value}</p>
          </div>
          <Frames frames={framesOf(exception)} showAll={showAll || !hasLibraries} contexts={contexts} />
        </section>
      ))}
    </div>
  )
}

interface FramesProps {
  frames: readonly Frame[]
  showAll: boolean
  contexts: Map<string, CodeContext | null> | undefined
}

function Frames({ frames, showAll, contexts }: FramesProps) {
  const visible = showAll ? frames : frames.filter(({ in_app }) => in_app)
  if (frames.length === 0) return <p className="px-4 pb-3 text-muted">No frames.</p>
  return (
    <>
      <ol className="border-t border-line">
        {visible.map((frame, index) => (
          <FrameRow
            key={`${frame.raw_id} ${index}`}
            frame={frame}
            context={contexts?.get(frame.raw_id) ?? null}
            startsOpen={index === 0}
          />
        ))}
      </ol>
      {visible.length < frames.length && (
        <p className="px-4 py-2 text-xs text-muted">{plural(frames.length - visible.length, 'library frame')} hidden</p>
      )}
    </>
  )
}

interface FrameRowProps {
  frame: Frame
  context: CodeContext | null
  startsOpen: boolean
}

function FrameRow({ frame, context, startsOpen }: FrameRowProps) {
  const [chosen, setOpen] = useState<boolean | null>(null)
  const open = context !== null && (chosen ?? startsOpen)
  const label = (
    <span className="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-2 text-left font-mono text-xs">
      <span className={cx('wrap-anywhere', frame.in_app ? 'font-medium text-text' : 'text-muted')}>{nameOf(frame)}</span>
      <span className="wrap-anywhere text-muted">{placeOf(frame)}</span>
    </span>
  )
  return (
    <li className="border-b border-line last:border-b-0">
      <div className="flex items-center gap-2 px-4 py-1.5">
        {context ? (
          <Button
            variant="ghost"
            size="sm"
            aria-expanded={open}
            aria-label={`Code of ${nameOf(frame)}`}
            onClick={() => setOpen(!open)}
          >
            <ChevronRight size={14} aria-hidden className={cx('transition-transform', open && 'rotate-90')} />
          </Button>
        ) : (
          <span aria-hidden className="w-7 shrink-0" />
        )}
        {label}
        {frame.in_app && <Badge>In app</Badge>}
      </div>
      {frame.resolve_failure && <p className="px-4 pb-1.5 pl-13 text-xs text-warning">{frame.resolve_failure}</p>}
      {open && <Code context={context} />}
    </li>
  )
}

function Code({ context }: { context: CodeContext }) {
  const lines = [...context.before, context.line, ...context.after]
  return (
    <pre
      tabIndex={0}
      role="region"
      aria-label={`Code around line ${context.line.number}`}
      className="overflow-x-auto border-t border-line bg-page py-2 font-mono text-xs leading-5"
    >
      <code className="block w-max min-w-full">
        {lines.map(({ number, line }) => (
          <span
            key={number}
            className={cx('block px-4', number === context.line.number && 'bg-danger-soft font-medium')}
          >
            <span className="mr-4 inline-block w-10 text-right text-muted select-none">{number}</span>
            {line}
          </span>
        ))}
      </code>
    </pre>
  )
}
