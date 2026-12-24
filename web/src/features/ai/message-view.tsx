import { createContext, type ReactNode, useContext } from 'react'

import { CodeBlock } from '@/components/code-block'
import { Markdown } from '@/features/dashboards/markdown'
import { cx } from '@/lib/cx'

import { type Message, parsed, type Part } from './messages'

interface Look {
  /** Marked wherever it is. */
  search: string
  markdown: boolean
}

const LookContext = createContext<Look>({ search: '', markdown: false })
export const MessageLook = LookContext.Provider

/** Text with all places of the search marked. */
export function Marked({ text }: { text: string }) {
  const search = useContext(LookContext).search.trim()
  if (search === '') return text
  const parts: ReactNode[] = []
  const [all, wanted] = [text.toLowerCase(), search.toLowerCase()]
  // Some letters are longer in lower case, and then the places would be wrong.
  if (all.length !== text.length) return text
  let from = 0
  for (let at = all.indexOf(wanted); at >= 0 && parts.length < 2000; at = all.indexOf(wanted, from)) {
    parts.push(text.slice(from, at), <mark key={at} className="rounded-sm bg-warning-soft text-text">{text.slice(at, at + search.length)}</mark>)
    from = at + search.length
  }
  parts.push(text.slice(from))
  return parts
}

export const ROLES: Record<string, string> = { user: 'User', assistant: 'Assistant', model: 'Assistant', system: 'System', developer: 'System', tool: 'Tool' }
export const roleName = (role: string) => (Object.hasOwn(ROLES, role) ? ROLES[role] : role)

/** A picture in the text would call the server of somebody else, who then knows who reads this. It becomes a link. */
export const withoutPictures = (text: string) => text.replace(/!\[([^\]]*)\]\(/g, (_, name: string) => `[${name || 'Picture'}](`)

function Said({ text }: { text: string }) {
  const { search, markdown } = useContext(LookContext)
  // While somebody searches, the text is as it was written, so that each place can be marked.
  if (markdown && search.trim() === '') return <Markdown text={withoutPictures(text)} />
  return (
    <p className="whitespace-pre-wrap wrap-anywhere">
      <Marked text={text} />
    </p>
  )
}

export function PartView({ part }: { part: Part }) {
  switch (part.kind) {
    case 'text':
      return <Said text={part.text} />
    case 'thinking':
      return (
        <details>
          <summary className="cursor-pointer text-muted">Thinking</summary>
          <p className="whitespace-pre-wrap text-muted wrap-anywhere">
            <Marked text={part.text} />
          </p>
        </details>
      )
    case 'image':
      return <img src={part.url} alt="Sent with the message" className="my-1 max-h-64 rounded-sm" />
    case 'call':
      return <Data title={`Calls ${part.name || 'a tool'}`} value={part.data} />
    case 'result':
      return <Data title={part.name ? `Result of ${part.name}` : 'Result'} value={part.data} />
    case 'other':
      return <Data title="Data" value={part.data} />
  }
}

export function Data({ title, value }: { title: string; value: unknown }) {
  const data = parsed(value)
  return (
    <div className="my-1">
      <p className="mb-1 font-medium">
        <Marked text={title} />
      </p>
      {typeof data === 'string' ? (
        <p className="whitespace-pre-wrap wrap-anywhere">
          <Marked text={data} />
        </p>
      ) : (
        <div className="[&_pre]:max-h-80">
          <CodeBlock code={JSON.stringify(data ?? null, null, 2)} label={title} />
        </div>
      )}
    </div>
  )
}

export function Conversation({ title, messages }: { title: string; messages: Message[] }) {
  if (messages.length === 0) return null
  return (
    <section aria-label={title}>
      <h3 className="mb-1.5 font-semibold">{title}</h3>
      <ol className="flex flex-col gap-2">
        {messages.map(({ role, parts }, index) => (
          <li key={index} className={cx('rounded-md border border-line px-3 py-2', title === 'Output' ? 'bg-accent-soft' : 'bg-sunken')}>
            <p className="text-xs font-medium text-muted">{roleName(role)}</p>
            {parts.map((part, at) => (
              <PartView key={at} part={part} />
            ))}
          </li>
        ))}
      </ol>
    </section>
  )
}
