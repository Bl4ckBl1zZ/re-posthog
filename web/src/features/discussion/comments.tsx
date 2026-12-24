import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ChevronRight, Ellipsis, MessageSquare, Pencil, Reply, SmilePlus, Trash2 } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useMe, useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { Menu, MenuItem } from '@/components/menu'
import { Popover } from '@/components/popover'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { PickBox } from '@/components/switch'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { Tooltip } from '@/components/tooltip'
import { displayName } from '@/features/auth/api'
import { cx } from '@/lib/cx'
import { plural } from '@/lib/format'

import {
  type About,
  type Comment,
  commentsKey,
  commentsQuery,
  createComment,
  type NewComment,
  react,
  setCompleted,
  updateComment,
} from './api'
import { Avatar } from './avatar'
import { Composer, type Draft, Editor, EMPTY } from './composer'
import { nounOf } from './sentences'
import { CommentText, mentionedIn } from './text'

const EMOJI = ['👍', '👎', '❤️', '🎉', '😄', '😕', '👀', '🚀', '🔥', '👏', '🙏', '💯', '✅', '❌', '❓', '💡', '🐛', '📈', '📉', '🤔', '😮', '😢', '🙌', '☕']

/** The draft of the box at the end. Those of answers have the id of their thread. */
const NEW = 'new'
const THREADS = 50

interface Thread {
  id: string
  /** Missing if it was deleted and has answers. */
  comment: Comment | undefined
  replies: Comment[]
}

function toThreads(comments: readonly Comment[]): Thread[] {
  const threads = new Map<string, Thread>()
  for (const comment of comments) {
    const id = comment.source_comment ?? comment.id
    const thread = threads.get(id) ?? { id, comment: undefined, replies: [] }
    if (comment.source_comment === null) thread.comment = comment
    else thread.replies.push(comment)
    threads.set(id, thread)
  }
  return [...threads.values()]
}

/** The comment that a link from a mail points to: `#discussion:<id>`, or PostHog's `#panel=discussion:<id>`. */
function commentInAddress(): string | null {
  return /discussion(?::|%3A)([\w-]+)/i.exec(window.location.hash)?.[1] ?? null
}

/** Everything that the parts of the list do to comments. Each reloads the list after it. */
function useCommentActions(about: About) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const refresh = () => queryClient.invalidateQueries({ queryKey: commentsKey(teamId, about) })
  const create = useMutation({
    mutationFn: (body: Omit<NewComment, 'scope' | 'item_id'>) =>
      createComment(teamId, { ...body, scope: about.scope, item_id: about.itemId }),
    onSuccess: refresh,
    onError: (error) => toast.error('Could not add the comment', error.message),
  })
  const update = useMutation({
    mutationFn: ({ id, ...body }: { id: string; content: string; mentions: string[] }) => updateComment(teamId, id, body),
    onSuccess: refresh,
    onError: (error) => toast.error('Could not save the comment', error.message),
  })
  const restore = useMutation({
    mutationFn: (id: string) => updateComment(teamId, id, { deleted: false }),
    onSuccess: refresh,
    onError: (error) => toast.error('Could not bring the comment back', error.message),
  })
  const remove = useMutation({
    mutationFn: (id: string) => updateComment(teamId, id, { deleted: true }),
    onSuccess: async (_, id) => {
      await refresh()
      toast.undoable('Comment deleted', () => restore.mutate(id))
    },
    onError: (error) => toast.error('Could not delete the comment', error.message),
  })
  const complete = useMutation({
    mutationFn: ({ id, done }: { id: string; done: boolean }) => setCompleted(teamId, id, done),
    onSuccess: refresh,
    onError: (error) => toast.error('Could not change the task', error.message),
  })
  const reaction = useMutation({
    mutationFn: ({ id, emoji, on }: { id: string; emoji: string; on: boolean }) => react(teamId, id, emoji, on),
    onSuccess: refresh,
    onError: (error) => toast.error('Could not save the reaction', error.message),
  })
  return { create, update, remove, complete, reaction }
}
type Actions = ReturnType<typeof useCommentActions>

export function Comments({ scope, itemId }: { scope: string; itemId: string }) {
  const teamId = useTeamId()
  const about = { scope, itemId }
  const noun = nounOf(scope)
  const [threads, setThreads] = useState(THREADS)
  const comments = useQuery({
    ...commentsQuery(teamId, about, threads),
    // The old list stays while more is loaded, but never that of another thing.
    placeholderData: (before, query) => (query?.queryKey[2] === scope && query.queryKey[3] === itemId ? before : undefined),
  })
  const actions = useCommentActions(about)
  const [drafts, setDrafts] = useState<Record<string, Draft>>({})
  const [replyingTo, setReplyingTo] = useState<string | null>(null)
  const [target] = useState(commentInAddress)
  const [expanded, setExpanded] = useState<Record<string, boolean>>({})
  const setDraft = (id: string, draft: Draft) => setDrafts((all) => ({ ...all, [id]: draft }))

  const send = (id: string, content: string, mentions: string[], asTask: boolean) =>
    actions.create.mutate(
      { content, mentions, ...(asTask && { is_task: true }), ...(id !== NEW && { source_comment: id }) },
      {
        onSuccess: () => {
          setDraft(id, EMPTY)
          if (id === NEW) return
          setExpanded((all) => ({ ...all, [id]: true }))
          setReplyingTo(null)
        },
      },
    )

  if (comments.error && !comments.data) {
    return <ErrorState error={comments.error} onRetry={() => void comments.refetch()} />
  }
  const list = toThreads(comments.data?.results ?? [])
  const older = comments.data?.older ?? 0
  return (
    <section aria-label="Discussion" className="flex flex-col gap-4">
      {!comments.data ? (
        <LoadingState label="Loading the discussion…" />
      ) : list.length === 0 ? (
        <EmptyState icon={<MessageSquare size={20} aria-hidden />} title="Start the discussion!">
          Comments about this {noun} are for your team. Share context or ideas without getting in the way of the {noun}{' '}
          itself.
        </EmptyState>
      ) : (
        <>
          {older > 0 && (
            <Button size="sm" loading={comments.isFetching} onClick={() => setThreads(threads + THREADS)}>
              Show {plural(older, 'earlier comment')}
            </Button>
          )}
          <ul className="flex flex-col gap-4">
            {list.map((thread) => {
              const isTarget = target !== null && (thread.id === target || thread.replies.some(({ id }) => id === target))
              const isReplying = replyingTo === thread.id
              return (
                <ThreadCard
                  key={thread.id}
                  thread={thread}
                  noun={noun}
                  actions={actions}
                  target={target}
                  isExpanded={isReplying || (expanded[thread.id] ?? isTarget)}
                  onExpand={(open) => {
                    setExpanded((all) => ({ ...all, [thread.id]: open }))
                    if (!open && isReplying) setReplyingTo(null)
                  }}
                  isReplying={isReplying}
                  onReply={() => setReplyingTo(thread.id)}
                  draft={drafts[thread.id] ?? EMPTY}
                  onDraft={(draft) => setDraft(thread.id, draft)}
                  onSend={(content, mentions) => send(thread.id, content, mentions, false)}
                />
              )
            })}
          </ul>
        </>
      )}
      <div className="border-t border-line pt-3">
        {replyingTo === null ? (
          <Composer
            about={noun}
            draft={drafts[NEW] ?? EMPTY}
            onChange={(draft) => setDraft(NEW, draft)}
            onSend={(content, mentions, asTask) => send(NEW, content, mentions, asTask)}
            isSending={actions.create.isPending}
          />
        ) : (
          <div className="flex justify-end">
            <Button size="sm" onClick={() => setReplyingTo(null)}>
              New comment
            </Button>
          </div>
        )}
      </div>
    </section>
  )
}

interface ThreadCardProps {
  thread: Thread
  noun: string
  actions: Actions
  target: string | null
  isExpanded: boolean
  onExpand: (open: boolean) => void
  isReplying: boolean
  onReply: () => void
  draft: Draft
  onDraft: (draft: Draft) => void
  onSend: (content: string, mentions: string[]) => void
}

function ThreadCard({ thread, noun, actions, target, isExpanded, onExpand, isReplying, onReply, draft, onDraft, onSend }: ThreadCardProps) {
  const { comment, replies } = thread
  const replyButton = !isReplying && (
    <Button size="sm" variant="ghost" onClick={onReply}>
      Reply
    </Button>
  )
  return (
    <li className={cx('rounded-lg border bg-surface', isReplying ? 'border-accent' : 'border-line')}>
      {comment ? (
        <CommentItem comment={comment} actions={actions} isTarget={comment.id === target} onReply={onReply} />
      ) : (
        <p className="px-3 py-2 font-medium text-muted italic">Deleted comment</p>
      )}
      {replies.length > 0 && (
        <div className="flex items-center gap-2 border-t border-line px-2 py-1 text-xs text-muted">
          <button
            type="button"
            aria-expanded={isExpanded}
            onClick={() => onExpand(!isExpanded)}
            className="flex min-h-7 flex-1 items-center gap-1 rounded-sm px-1 text-left hover:text-text"
          >
            <ChevronRight size={12} aria-hidden className={cx('transition-transform', isExpanded && 'rotate-90')} />
            {plural(replies.length, 'reply', 'replies')}
          </button>
          {!isExpanded && replyButton}
        </div>
      )}
      {isExpanded &&
        replies.map((reply) => (
          <CommentItem key={reply.id} comment={reply} actions={actions} isTarget={reply.id === target} onReply={onReply} />
        ))}
      {isReplying ? (
        <div className="border-t border-line p-2">
          <Composer
            about={noun}
            isReply
            autoFocus
            draft={draft}
            onChange={onDraft}
            onSend={onSend}
            isSending={actions.create.isPending}
          />
        </div>
      ) : (
        (isExpanded || replies.length === 0) && (
          <div className="flex justify-end border-t border-line px-2 py-1">{replyButton}</div>
        )
      )}
    </li>
  )
}

function CommentItem({
  comment,
  actions,
  isTarget,
  onReply,
}: {
  comment: Comment
  actions: Actions
  isTarget: boolean
  onReply: () => void
}) {
  const me = useMe()
  const box = useRef<HTMLDivElement>(null)
  const [editing, setEditing] = useState<Draft | null>(null)
  const isMine = comment.created_by?.uuid === me.uuid
  const isDone = comment.completed_at !== null
  const name = comment.created_by ? displayName(comment.created_by) : 'Former member'
  const isPicked = (emoji: string) =>
    comment.reactions.some((reaction) => reaction.emoji === emoji && reaction.users.some(({ uuid }) => uuid === me.uuid))
  const toggle = (emoji: string) => actions.reaction.mutate({ id: comment.id, emoji, on: !isPicked(emoji) })
  const save = () => {
    if (!editing || editing.text.trim() === '') return
    const body = { content: editing.text.trim(), mentions: mentionedIn(editing.text, editing.people) }
    actions.update.mutate({ id: comment.id, ...body }, { onSuccess: () => setEditing(null) })
  }
  useEffect(() => {
    if (isTarget) box.current?.scrollIntoView({ block: 'nearest' })
  }, [isTarget])
  return (
    <div
      ref={box}
      data-comment={comment.id}
      className={cx('group flex items-start gap-2 px-3 py-2', (isTarget || editing) && 'bg-accent-soft/50')}
    >
      {comment.is_task && (
        <Tooltip
          content={
            isDone ? `Completed by ${comment.completed_by ? displayName(comment.completed_by) : 'a former member'}` : 'Mark as complete'
          }
        >
          <span className="mt-1 flex shrink-0">
            <PickBox
              label={isDone ? 'Completed. Open it again' : 'Mark as complete'}
              checked={isDone}
              onChange={(done) => actions.complete.mutate({ id: comment.id, done })}
            />
          </span>
        </Tooltip>
      )}
      <Avatar person={comment.created_by} size={comment.source_comment ? 'md' : 'lg'} />
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <div className="flex min-h-7 items-center gap-2">
          <span className="min-w-0 truncate font-semibold">{name}</span>
          {comment.is_task && <Badge tone={isDone ? 'success' : 'warning'}>{isDone ? 'Completed' : 'Task'}</Badge>}
          <span className="ml-auto shrink-0 text-xs text-muted">
            <TimeAgo value={comment.created_at} />
          </span>
          <span className="flex shrink-0 items-center">
            <EmojiPicker onPick={toggle} />
            <Menu
              align="end"
              trigger={<IconButton size="sm" label={`Actions for the comment of ${name}`} icon={<Ellipsis size={14} aria-hidden />} />}
            >
              <MenuItem icon={<Reply size={14} aria-hidden />} onSelect={onReply}>
                Reply
              </MenuItem>
              {isMine && (
                <MenuItem
                  icon={<Pencil size={14} aria-hidden />}
                  onSelect={() => setEditing({ text: comment.content, people: comment.mentions })}
                >
                  Edit
                </MenuItem>
              )}
              {isMine && (
                <MenuItem icon={<Trash2 size={14} aria-hidden />} danger onSelect={() => actions.remove.mutate(comment.id)}>
                  Delete
                </MenuItem>
              )}
            </Menu>
          </span>
        </div>
        {editing ? (
          <div className="flex flex-col gap-2">
            <Editor
              label="Edit comment"
              placeholder="Edit comment"
              draft={editing}
              onChange={setEditing}
              onSend={save}
              disabled={actions.update.isPending}
              autoFocus
            />
            <div className="flex justify-end gap-2">
              <Button size="sm" onClick={() => setEditing(null)} disabled={actions.update.isPending}>
                Cancel
              </Button>
              <Button size="sm" variant="primary" onClick={save} disabled={editing.text.trim() === ''} loading={actions.update.isPending}>
                Save
              </Button>
            </div>
          </div>
        ) : (
          <div className={cx(isDone && 'text-muted line-through')}>
            <CommentText text={comment.content} mentions={comment.mentions} />
          </div>
        )}
        {!editing && (comment.version > 0 || comment.reactions.length > 0) && (
          <div className="flex flex-wrap items-center gap-1">
            {comment.version > 0 && <span className="mr-auto text-xs text-muted italic">(edited)</span>}
            {comment.reactions.map(({ emoji, users }) => {
              const names = users.map((user) => (user.uuid === me.uuid ? 'you' : displayName(user))).join(', ')
              return (
                <Tooltip key={emoji} content={names}>
                  <button
                    type="button"
                    aria-pressed={isPicked(emoji)}
                    aria-label={`${emoji} from ${names}`}
                    onClick={() => toggle(emoji)}
                    className="inline-flex h-7 items-center gap-1 rounded-md border border-line px-1.5 text-xs font-medium hover:bg-sunken aria-pressed:border-accent aria-pressed:bg-accent-soft"
                  >
                    <span aria-hidden>{emoji}</span>
                    {users.length}
                  </button>
                </Tooltip>
              )
            })}
          </div>
        )}
      </div>
    </div>
  )
}

function EmojiPicker({ onPick }: { onPick: (emoji: string) => void }) {
  const [open, setOpen] = useState(false)
  return (
    <Popover
      label="Reactions"
      open={open}
      onOpenChange={setOpen}
      align="end"
      trigger={<IconButton size="sm" label="Add a reaction" icon={<SmilePlus size={14} aria-hidden />} />}
    >
      <div className="grid grid-cols-6 gap-0.5 p-1">
        {EMOJI.map((emoji) => (
          <button
            key={emoji}
            type="button"
            aria-label={emoji}
            className="flex size-8 items-center justify-center rounded-sm text-base hover:bg-sunken"
            onClick={() => {
              setOpen(false)
              onPick(emoji)
            }}
          >
            {emoji}
          </button>
        ))}
      </div>
    </Popover>
  )
}
