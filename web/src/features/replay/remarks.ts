import type { Comment } from '@/features/discussion/api'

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

const EMOJI = /^\p{Extended_Pictographic}(?:\uFE0F|\u200D\p{Extended_Pictographic}|\p{Emoji_Modifier})*$/u

export function remarksOf(comments: readonly Comment[]): Remark[] {
  return comments
    .filter(({ source_comment }) => source_comment === null)
    .map(({ id, content, item_time, created_by, created_at }) => ({
      id,
      time: item_time === null ? null : Date.parse(item_time),
      text: content,
      isEmoji: EMOJI.test(content.trim()),
      author: created_by ? created_by.name || created_by.email : 'Somebody who left',
      created: created_at,
    }))
    .sort((a, b) => (a.time ?? 0) - (b.time ?? 0))
}
