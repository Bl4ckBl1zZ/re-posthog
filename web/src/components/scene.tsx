import { ChevronDown, ChevronUp, PanelRight, Pencil } from 'lucide-react'
import { type KeyboardEvent, type ReactNode, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { createPortal } from 'react-dom'

import { useScenePanel } from '@/app/scene-panel'
import { cx } from '@/lib/cx'
import { showKeys, useShortcut } from '@/lib/shortcuts'
import { isBoolean, useStored } from '@/lib/stored'

import { AppLink } from './app-link'
import { IconButton } from './button'
import { TYPING } from './field'
import { Kbd } from './page'
import { toast } from './toast'
import { Tooltip } from './tooltip'

interface SceneHeaderProps {
  name: string
  /** Saves another name. Without it the name is only text. */
  onRename?: (name: string) => Promise<unknown>
  description?: string | null
  onDescribe?: (text: string) => Promise<unknown>
  canEdit?: boolean
  icon?: ReactNode
  /** Left of the name, such as a `BackLink`. */
  back?: ReactNode
  /** Buttons at the right, main action last. */
  actions?: ReactNode
  /** Below the name: badges, tabs, filters. */
  children?: ReactNode
  /** Right behind the name, such as the state of a thing. */
  suffix?: ReactNode
}

/**
 * The head of a page. Stays in sight while the page scrolls. A click on the name or the text edits it in place: Enter or
 * leaving the box saves, Escape gives up. Also sets the title of the browser tab.
 */
export function SceneHeader({ name, onRename, description, onDescribe, canEdit = true, icon, back, actions, children, suffix }: SceneHeaderProps) {
  const [showText, setShowText] = useStored('scene-description', isBoolean, true)
  const hasPanel = useHasScenePanel()
  const panel = useScenePanel()
  const [isScrolled, sentinel] = useIsScrolled()
  const canDescribe = canEdit && onDescribe !== undefined
  const hasText = canDescribe || Boolean(description)
  return (
    <>
      <title>{`${name || 'Untitled'} · Analytics`}</title>
      <div ref={sentinel} aria-hidden className="h-px w-px" />
      <header className={cx('group/scene z-20 -mt-px border-b bg-page py-2 md:sticky md:top-0', isScrolled ? 'border-transparent md:border-line' : 'border-transparent')}>
        <div className="flex flex-col gap-1 md:flex-row md:items-start md:gap-3">
          <div className="flex min-w-0 flex-1 items-center gap-1.5">
            {back && <div className="shrink-0 text-xs text-muted">{back}</div>}
            {icon && (
              <span aria-hidden className="hidden size-7.5 shrink-0 items-center justify-center text-muted md:flex">
                {icon}
              </span>
            )}
            <EditInPlace
              key={`name ${name}`}
              label="name"
              value={name}
              placeholder="Untitled"
              {...(canEdit && onRename && { onSave: onRename })}
              isHeading
            />
            {suffix}
            {hasText && (
              <span className={cx('shrink-0 transition-opacity md:opacity-50 md:group-hover/scene:opacity-100 md:focus-within:opacity-100', isScrolled && 'md:invisible')}>
                <IconButton
                  size="sm"
                  label={showText ? 'Hide description' : 'Show description'}
                  aria-expanded={showText}
                  icon={showText ? <ChevronUp size={14} aria-hidden /> : <ChevronDown size={14} aria-hidden />}
                  onClick={() => setShowText(!showText)}
                />
              </span>
            )}
          </div>
          {(actions || hasPanel) && (
            <div className="flex flex-wrap items-center justify-end gap-1 self-end max-md:order-first md:self-start">
              {actions}
              {hasPanel && (
                <IconButton
                  label={panel.open ? 'Close the panel' : 'Open the panel with actions and details'}
                  aria-expanded={panel.open}
                  icon={<PanelRight size={16} aria-hidden />}
                  onClick={() => panel.toggle()}
                />
              )}
            </div>
          )}
        </div>
      </header>
      {hasText && showText && (
        <div className="mb-3 max-w-3xl">
          <EditInPlace
            key={`text ${description ?? ''}`}
            label="description"
            value={description ?? ''}
            placeholder="Enter description (optional)"
            {...(canDescribe && { onSave: onDescribe })}
          />
        </div>
      )}
      {children && <div className="mb-4">{children}</div>}
    </>
  )
}

/** Whether the start of the page is out of sight. */
function useIsScrolled() {
  const [isScrolled, setScrolled] = useState(false)
  const sentinel = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const element = sentinel.current
    if (!element || typeof IntersectionObserver === 'undefined') return
    const observer = new IntersectionObserver((entries) => setScrolled(entries.at(-1)?.isIntersecting === false))
    observer.observe(element)
    return () => observer.disconnect()
  }, [])
  return [isScrolled, sentinel] as const
}

interface EditInPlaceProps {
  /** In lower case: "Edit name". */
  label: string
  value: string
  placeholder: string
  onSave?: (value: string) => Promise<unknown>
  /** The name of the page, on one line. */
  isHeading?: boolean
}

/** Text that turns into a box when it is pressed. Give it a `key` with the value, so that it follows the server. */
export function EditInPlace({ label, value, placeholder, onSave, isHeading = false }: EditInPlaceProps) {
  const [text, setText] = useState<string | null>(null)
  // Shown at once, before the server has answered.
  const [saved, setSaved] = useState(value)
  const button = useRef<HTMLButtonElement>(null)
  const hasEnded = useRef(false)
  const look = isHeading ? 'text-lg leading-7 font-semibold' : 'text-sm'

  const end = (next: string | null, byKey: boolean) => {
    // Taking the box away makes it lose the focus, which would save a second time.
    if (hasEnded.current) return
    hasEnded.current = true
    setText(null)
    if (byKey) requestAnimationFrame(() => button.current?.focus())
    const clean = next?.trim()
    if (clean === undefined || clean === saved || !onSave) return
    // A name is needed. An empty description is one that was taken away.
    if (isHeading && clean === '') return
    const before = saved
    setSaved(clean)
    onSave(clean).catch((error: unknown) => {
      setSaved(before)
      // What was typed is not lost.
      hasEnded.current = false
      setText(clean)
      toast.error(`The ${label} was not saved`, error instanceof Error ? error.message : undefined)
    })
  }

  if (text !== null) {
    const props = {
      'aria-label': label.charAt(0).toUpperCase() + label.slice(1),
      autoFocus: true,
      value: text,
      placeholder: isHeading ? 'Enter name' : placeholder,
      onBlur: () => end(text, false),
      onKeyDown: (event: KeyboardEvent) => {
        if (event.nativeEvent.isComposing) return
        if (event.key === 'Escape') {
          event.preventDefault()
          end(null, true)
        } else if (event.key === 'Enter' && (isHeading || !event.shiftKey)) {
          event.preventDefault()
          end(text, true)
        }
      },
      className: cx('w-full min-w-0 rounded-md border border-control bg-surface px-1.5 outline-none focus:border-accent', TYPING, look),
    }
    return isHeading ? (
      <h1 className="min-w-0 flex-1">
        <input {...props} onChange={(event) => setText(event.target.value)} />
      </h1>
    ) : (
      <textarea {...props} rows={Math.min(8, text.split('\n').length + 1)} onChange={(event) => setText(event.target.value)} />
    )
  }

  const content = saved === '' ? <span className="font-normal text-muted">{onSave || isHeading ? placeholder : 'No description'}</span> : saved
  if (!onSave) {
    return isHeading ? (
      <h1 className={cx(look, 'min-w-0 truncate px-1.5')}>{content}</h1>
    ) : (
      <p className={cx(look, 'px-1.5 whitespace-pre-line wrap-anywhere text-muted')}>{content}</p>
    )
  }
  const edit = (
    <button
      ref={button}
      type="button"
      onClick={() => {
        hasEnded.current = false
        setText(saved)
      }}
      className={cx(
        look,
        'group/edit flex max-w-full min-w-0 items-center gap-1.5 rounded-md border border-transparent px-1.5 text-left hover:bg-sunken',
        !isHeading && 'py-0.5 text-muted',
      )}
    >
      <span className={isHeading ? 'truncate' : 'whitespace-pre-line wrap-anywhere'}>{content}</span>
      <Pencil size={isHeading ? 14 : 12} aria-hidden className="shrink-0 text-muted opacity-0 group-hover/edit:opacity-100 group-focus-visible/edit:opacity-100" />
    </button>
  )
  return isHeading ? (
    <h1 className="flex min-w-0">
      <Tooltip content={`Edit ${label}`}>{edit}</Tooltip>
    </h1>
  ) : (
    <Tooltip content={`Edit ${label}`}>{edit}</Tooltip>
  )
}

/**
 * The place of the panel, and whether a page has something for it. The page says what is in the panel, while the frame says
 * where it is, so the content goes there through a portal.
 */
let place: HTMLElement | null = null
let panels = 0
const listeners = new Set<() => void>()
const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => listeners.delete(listener)
}
const tell = () => {
  for (const listener of listeners) listener()
}
const takePlace = (element: HTMLElement | null) => {
  if (element === place) return
  place = element
  tell()
}

/** Whether the page that is open has a panel. Without one there is nothing to open. */
export const useHasScenePanel = () => useSyncExternalStore(subscribe, () => panels > 0)

/** Where `ScenePanel` puts what the page gives it. Once in the frame, inside of the box at the right. */
export function ScenePanelOutlet() {
  return <div ref={takePlace} id="scene-panel" className="flex min-w-0 flex-col" />
}

/** The panel at the right with actions, tags and facts. The frame gives it its place and remembers if it is open. */
export function ScenePanel({ children }: { children: ReactNode }) {
  const { open } = useScenePanel()
  const outlet = useSyncExternalStore(subscribe, () => place)
  useEffect(() => {
    panels += 1
    tell()
    return () => {
      panels -= 1
      tell()
    }
  }, [])
  if (!open) return null
  const content = <div className="flex flex-col gap-2 divide-y divide-line [&>*:not(:first-child)]:pt-2">{children}</div>
  // Without a frame around the page, as in a gallery, it stands where it was written.
  return outlet ? createPortal(content, outlet) : <aside className="mb-4 rounded-lg border border-line p-2">{content}</aside>
}

export function ScenePanelSection({ title, children }: { title?: string; children: ReactNode }) {
  return (
    <section {...(title !== undefined && { 'aria-label': title })} className="flex min-w-0 flex-col gap-px">
      {title !== undefined && <h2 className="px-1.5 pb-0.5 text-xs font-medium text-muted">{title}</h2>}
      {children}
    </section>
  )
}

interface ScenePanelActionProps {
  icon: ReactNode
  label: string
  onClick?: () => void
  /** Leads to another page instead. */
  href?: string
  danger?: boolean
  /** Turns it off and says why. */
  disabledReason?: string
  /** Also runs it by these keys, as in `useShortcut`. */
  shortcut?: string
}

/** One line of the panel that does something. */
export function ScenePanelAction({ icon, label, onClick, href, danger = false, disabledReason, shortcut }: ScenePanelActionProps) {
  const isOff = disabledReason !== undefined
  useShortcut(shortcut ?? '', label, () => onClick?.(), { enabled: shortcut !== undefined && onClick !== undefined && !isOff })
  const className = cx(
    'flex min-h-7.5 w-full items-center gap-2 rounded-md px-1.5 py-1 text-left pointer-coarse:min-h-10',
    isOff ? 'cursor-not-allowed opacity-50' : 'hover:bg-sunken',
    danger && 'text-danger',
  )
  const content = (
    <>
      <span className={cx('flex w-4 shrink-0 justify-center', !danger && 'text-muted')}>{icon}</span>
      <span className="min-w-0 flex-1 truncate">{label}</span>
      {shortcut !== undefined && !isOff && (
        <span aria-hidden className="flex shrink-0 gap-0.5">
          {showKeys(shortcut).flat().map((key, index) => (
            <Kbd key={index}>{key}</Kbd>
          ))}
        </span>
      )}
    </>
  )
  if (href !== undefined && !isOff) {
    return (
      <AppLink href={href} className={className} {...(onClick && { onClick })}>
        {content}
      </AppLink>
    )
  }
  const button = (
    <button type="button" aria-disabled={isOff || undefined} onClick={() => !isOff && onClick?.()} className={className}>
      {content}
    </button>
  )
  return isOff ? <Tooltip content={disabledReason}>{button}</Tooltip> : button
}
