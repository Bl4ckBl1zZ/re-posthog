import type { Comment } from '@/features/discussion/api'

import { formatClock } from './format'

/** How the discussion names recordings. */
export const SCOPE = 'Replay'
/** Threads that are shown on the timeline. */
export const THREADS = 200

/** A comment at a moment of a recording. */
export interface Remark {
  id: string
  /** Milliseconds, or null if it is about the whole recording. */
  time: number | null
  text: string
  /** The text is only an emoji. */
  isEmoji: boolean
  author: string
  created: string
}

const MOMENT = /^\[(?:(\d+):)?(\d{1,2}):(\d{2})\]\s*/

/** The moment is the start of the text, such as `[1:23] Look at this`, so that it can be read in the discussion too. */
export const withMoment = (text: string, seconds: number) => `[${formatClock(seconds)}] ${text}`

export function readMoment(text: string): { seconds: number | null; text: string } {
  const found = MOMENT.exec(text)
  if (!found) return { seconds: null, text }
  const [all, h = '0', m = '0', s = '0'] = found
  return { seconds: Number(h) * 3600 + Number(m) * 60 + Number(s), text: text.slice(all.length) }
}

const EMOJI = /^\p{Extended_Pictographic}(?:\uFE0F|\u200D\p{Extended_Pictographic}|\p{Emoji_Modifier})*$/u

export function remarksOf(comments: readonly Comment[], start: number): Remark[] {
  return comments
    .filter(({ source_comment }) => source_comment === null)
    .map(({ id, content, created_by, created_at }) => {
      const { seconds, text } = readMoment(content)
      return {
        id,
        time: seconds === null ? null : start + seconds * 1000,
        text,
        isEmoji: EMOJI.test(text.trim()),
        author: created_by ? created_by.name || created_by.email : 'Somebody who left',
        created: created_at,
      }
    })
    .sort((a, b) => (a.time ?? 0) - (b.time ?? 0))
}
