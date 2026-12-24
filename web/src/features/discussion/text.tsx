import type { ReactNode } from 'react'

import { displayName } from '@/features/auth/api'

import type { Person } from './api'

/** The `@…` that the text cursor stands in. It begins a word, and a name has at most three words. */
export function findMention(text: string, caret: number): { start: number; search: string } | null {
  const before = text.slice(0, caret)
  const start = before.lastIndexOf('@')
  if (start < 0 || (start > 0 && !/\s|\(/.test(before.charAt(start - 1)))) return null
  const search = before.slice(start + 1)
  if (search.length > 60 || /\n/.test(search) || /^\s/.test(search) || search.split(' ').length > 3) return null
  return { start, search }
}

/** Those of `people` whose name still stands in the text. */
export const mentionedIn = (text: string, people: readonly Person[]): string[] =>
  people.filter((person) => text.includes(`@${displayName(person)}`)).map(({ uuid }) => uuid)

const escaped = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')

/** Trailing marks belong to the sentence, not to the address. */
const splitAddress = (found: string) => {
  const address = found.replace(/[.,;:!?)\]]+$/, '')
  return [address, found.slice(address.length)] as const
}

/**
 * The text of a comment, with links, `code`, **bold** and the names of people. Nothing in it is
 * ever read as HTML, and no picture is loaded.
 */
export function CommentText({ text, mentions }: { text: string; mentions: readonly Person[] }) {
  // The longest first, so that `@Kim Sample` is not found as `@Kim`.
  const names = mentions.map((person) => `@${displayName(person)}`).toSorted((a, b) => b.length - a.length)
  const parts = ['https?:\\/\\/[^\\s<>"]+', '`[^`\\n]+`', '\\*\\*[^*\\n]+\\*\\*', ...names.map(escaped)]
  const found = text.split(new RegExp(`(${parts.join('|')})`, 'g'))
  return (
    <p className="wrap-anywhere whitespace-pre-wrap">
      {found.map((part, index): ReactNode => {
        // What fits the pattern stands at the odd places.
        if (index % 2 === 0) return part
        if (names.includes(part)) {
          return (
            <span key={index} className="rounded-sm bg-accent-soft px-0.5 font-medium text-accent">
              {part}
            </span>
          )
        }
        if (part.startsWith('`')) {
          return (
            <code key={index} className="rounded-sm bg-sunken px-1 font-mono text-xs">
              {part.slice(1, -1)}
            </code>
          )
        }
        if (part.startsWith('**')) return <strong key={index}>{part.slice(2, -2)}</strong>
        const [address, rest] = splitAddress(part)
        return (
          <span key={index}>
            <a href={address} target="_blank" rel="noopener noreferrer nofollow" className="text-accent underline underline-offset-2">
              {address}
            </a>
            {rest}
          </span>
        )
      })}
    </p>
  )
}
