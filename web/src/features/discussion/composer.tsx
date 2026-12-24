import { useQuery } from '@tanstack/react-query'
import { type KeyboardEvent, useEffect, useId, useRef, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Button } from '@/components/button'
import { CONTROL, TYPING } from '@/components/field'
import { POPUP, POPUP_ITEM } from '@/components/popup'
import { displayName } from '@/features/auth/api'
import { membersQuery } from '@/features/settings/api'
import { cx } from '@/lib/cx'

import type { Person } from './api'
import { Avatar } from './avatar'
import { findMention, mentionedIn } from './text'

/** What was typed and not sent. The people are those chosen from the list, who may be deleted from the text again. */
export interface Draft {
  text: string
  people: Person[]
}
export const EMPTY: Draft = { text: '', people: [] }

const MOST = 6

/** A text box in which `@` offers the members. Ctrl or Cmd with Enter sends. */
export function Editor({
  label,
  placeholder,
  draft,
  onChange,
  onSend,
  disabled = false,
  autoFocus = false,
}: {
  label: string
  placeholder: string
  draft: Draft
  onChange: (draft: Draft) => void
  onSend: () => void
  disabled?: boolean
  autoFocus?: boolean
}) {
  const { organization } = useCurrentProject()
  const members = useQuery(membersQuery(organization.id))
  const box = useRef<HTMLTextAreaElement>(null)
  const listId = useId()
  const [caret, setCaret] = useState(0)
  const [active, setActive] = useState(0)
  /** Where a list was closed with Escape. It stays closed for that `@`. */
  const [closedAt, setClosedAt] = useState<number | null>(null)
  /** Where the text cursor has to be once the text is there. */
  const [next, setNext] = useState<number | null>(null)

  useEffect(() => {
    if (next === null || !box.current) return
    box.current.focus()
    box.current.setSelectionRange(next, next)
    setNext(null)
  }, [next])

  useEffect(() => {
    if (autoFocus) box.current?.focus()
  }, [autoFocus])

  const mention = findMention(draft.text, caret)
  const found =
    mention === null || mention.start === closedAt
      ? []
      : (members.data ?? [])
          .map(({ user }) => user)
          .filter((user) => `${user.name} ${user.email}`.toLowerCase().includes(mention.search.toLowerCase()))
          .slice(0, MOST)
  const isOpen = found.length > 0
  const chosen = Math.min(active, found.length - 1)

  const pick = (person: Person | undefined) => {
    if (!mention || !person) return
    const name = `@${displayName(person)} `
    const people = draft.people.some(({ uuid }) => uuid === person.uuid) ? draft.people : [...draft.people, person]
    onChange({ text: draft.text.slice(0, mention.start) + name + draft.text.slice(caret), people })
    const end = mention.start + name.length
    setCaret(end)
    setNext(end)
    setActive(0)
  }

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
      event.preventDefault()
      if (draft.text.trim() !== '' && !disabled) onSend()
      return
    }
    if (!isOpen) return
    const move = event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0
    if (move !== 0) {
      event.preventDefault()
      setActive((chosen + move + found.length) % found.length)
    } else if (event.key === 'Enter' || event.key === 'Tab') {
      event.preventDefault()
      pick(found[chosen])
    } else if (event.key === 'Escape') {
      event.preventDefault()
      event.stopPropagation()
      setClosedAt(mention?.start ?? null)
    }
  }

  return (
    <div className="relative">
      <textarea
        ref={box}
        aria-label={label}
        placeholder={placeholder}
        rows={3}
        maxLength={10_000}
        value={draft.text}
        // Not `disabled`: that would lose the focus while it is sent.
        readOnly={disabled}
        aria-autocomplete="list"
        aria-controls={listId}
        aria-activedescendant={isOpen ? `${listId}-${chosen}` : undefined}
        onChange={({ target }) => {
          onChange({ ...draft, text: target.value })
          setCaret(target.selectionStart)
          setActive(0)
        }}
        onSelect={({ currentTarget }) => setCaret(currentTarget.selectionStart)}
        onKeyDown={onKeyDown}
        className={cx(CONTROL, TYPING, 'block h-auto w-full resize-y py-1.5')}
      />
      <ul
        id={listId}
        role="listbox"
        aria-label="Members"
        hidden={!isOpen}
        className={cx(POPUP, 'absolute top-full left-0 z-50 mt-1 w-full max-w-80 p-1')}
      >
        {found.map((person, index) => (
          <li
            key={person.uuid}
            id={`${listId}-${index}`}
            role="option"
            aria-selected={index === chosen}
            data-highlighted={index === chosen || undefined}
            className={POPUP_ITEM}
            // The box keeps the focus.
            onMouseDown={(event) => event.preventDefault()}
            onMouseEnter={() => setActive(index)}
            onClick={() => pick(person)}
          >
            <Avatar person={person} size="sm" />
            <span className="min-w-0 truncate">{displayName(person)}</span>
            <span className="min-w-0 truncate text-xs text-muted">{person.name && person.email}</span>
          </li>
        ))}
      </ul>
    </div>
  )
}

/** The box for a new comment or an answer, with its buttons. */
export function Composer({
  about,
  isReply = false,
  draft,
  onChange,
  onSend,
  isSending,
  autoFocus = false,
}: {
  /** Such as `insight`. */
  about: string
  isReply?: boolean
  draft: Draft
  onChange: (draft: Draft) => void
  onSend: (content: string, mentions: string[], asTask: boolean) => void
  isSending: boolean
  autoFocus?: boolean
}) {
  const send = (asTask: boolean) => onSend(draft.text.trim(), mentionedIn(draft.text, draft.people), asTask)
  const isEmpty = draft.text.trim() === ''
  const size = isReply ? 'sm' : 'md'
  return (
    <div className="flex flex-col gap-2">
      <Editor
        label={isReply ? 'Reply' : 'New comment'}
        placeholder={isReply ? 'Reply…' : `Comment on this ${about}`}
        draft={draft}
        onChange={onChange}
        onSend={() => send(false)}
        disabled={isSending}
        autoFocus={autoFocus}
      />
      <div className="flex flex-wrap items-center justify-end gap-2">
        {!isReply && (
          <Button size={size} disabled={isEmpty || isSending} onClick={() => send(true)}>
            Add as task
          </Button>
        )}
        <Button
          size={size}
          variant="primary"
          disabled={isEmpty}
          loading={isSending}
          onClick={() => send(false)}
          title="Ctrl or ⌘ with Enter"
        >
          {isReply ? 'Add reply' : 'Add comment'}
        </Button>
      </div>
    </div>
  )
}
