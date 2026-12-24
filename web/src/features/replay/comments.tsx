import { useQuery, useQueryClient } from '@tanstack/react-query'
import { MessageSquare } from 'lucide-react'
import { useMemo, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { toast } from '@/components/toast'
import { commentsKey, commentsQuery, createComment } from '@/features/discussion/api'
import { type Draft, Editor, EMPTY } from '@/features/discussion/composer'
import { mentionedIn } from '@/features/discussion/text'

import { builtInQuery, builtInRecordingsQuery } from './api'
import { formatClock } from './format'
import { type Remark, remarksOf, SCOPE, THREADS } from './remarks'

export const EMOJI = ['👍', '👎', '🔥', '😍', '😂', '😮', '😢', '🤔', '👏', '🎉', '🐛', '💡']

/** The comments of a recording. Without them, the player still works. */
export function useRemarks(sessionId: string): Remark[] {
  const teamId = useTeamId()
  const comments = useQuery({ ...commentsQuery(teamId, { scope: SCOPE, itemId: sessionId }, THREADS), retry: false })
  return useMemo(() => remarksOf(comments.data?.results ?? []), [comments.data])
}

export function useNewRemark(sessionId: string, start: number) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({ text, seconds, mentions = [] }: { text: string; seconds: number; mentions?: string[] }) =>
      createComment(teamId, { scope: SCOPE, item_id: sessionId, item_time: new Date(start + seconds * 1000).toISOString(), content: text, mentions }),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: builtInQuery(teamId).queryKey, exact: true })
      // The newest comment is on top there. While somebody watches that list, it must not change its order.
      void queryClient.invalidateQueries({ queryKey: builtInRecordingsQuery(teamId, 'commented').queryKey, refetchType: 'none' })
      return queryClient.invalidateQueries({ queryKey: commentsKey(teamId, { scope: SCOPE, itemId: sessionId }) })
    },
    onError: (error) => toast.error('Could not add the comment', error.message),
  })
}

interface BoxProps {
  sessionId: string
  /** Of the recording, in milliseconds. */
  start: number
  /** Where the recording stands, in seconds after its start. */
  seconds: number
  onClose: () => void
}

/** Writes a comment at this moment. */
export function CommentBox({ sessionId, start, seconds, onClose }: BoxProps) {
  const [draft, setDraft] = useState<Draft>(EMPTY)
  // The player stands still, but someone can start it again while writing.
  const [at] = useState(seconds)
  const add = useNewRemark(sessionId, start)
  const send = () => {
    const text = draft.text.trim()
    if (text === '') return
    add.mutate({ text, seconds: at, mentions: mentionedIn(draft.text, draft.people) }, { onSuccess: onClose })
  }
  return (
    <section
      aria-label="New comment"
      className="flex flex-col gap-2 border-t border-line p-3"
      onKeyDown={(event) => {
        if (event.key !== 'Escape') return
        // Not also the dialog around the player.
        event.stopPropagation()
        onClose()
      }}
    >
      <Editor
        autoFocus
        label={`Comment at ${formatClock(at)}`}
        placeholder={`Comment at ${formatClock(at)}. Use @ to tell somebody.`}
        draft={draft}
        onChange={setDraft}
        onSend={send}
        disabled={add.isPending}
      />
      <div className="flex justify-end gap-2">
        <Button size="sm" onClick={onClose}>
          Cancel
        </Button>
        <Button size="sm" variant="primary" icon={<MessageSquare size={14} aria-hidden />} loading={add.isPending} disabled={draft.text.trim() === ''} onClick={send}>
          Add comment
        </Button>
      </div>
    </section>
  )
}

/** Reacts to this moment. */
export function EmojiBox({ sessionId, start, seconds, onClose }: BoxProps) {
  const add = useNewRemark(sessionId, start)
  return (
    <div role="group" aria-label="React with an emoji" className="flex flex-wrap items-center gap-1 border-t border-line px-3 py-2">
      {EMOJI.map((emoji, index) => (
        <button
          key={emoji}
          type="button"
          autoFocus={index === 0}
          aria-label={`React with ${emoji}`}
          onClick={() => {
            add.mutate({ text: emoji, seconds })
            onClose()
          }}
          className="size-8 rounded-md text-lg hover:bg-sunken"
        >
          {emoji}
        </button>
      ))}
      <span className="flex-1" />
      <Button size="sm" variant="ghost" onClick={onClose}>
        Cancel
      </Button>
    </div>
  )
}
