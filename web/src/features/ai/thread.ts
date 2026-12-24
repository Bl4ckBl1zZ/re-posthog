import type { TraceEvent } from './api'
import { type Message, readMessages } from './messages'

export type Texts = ReadonlyMap<string, Record<string, unknown>>

export interface Turn {
  message: Message
  /** The step that said it first. */
  event: TraceEvent
  /** Not something that a person or the model has said to the other: prompts of the app and work with tools. */
  isInternal: boolean
}

const outputOf = (properties: Record<string, unknown>) =>
  readMessages(properties.$ai_output_choices ?? properties.$ai_output, 'assistant')

function isInternal({ role, parts }: Message): boolean {
  if (['system', 'developer', 'tool'].includes(role)) return true
  return !parts.some(({ kind }) => kind === 'text' || kind === 'image')
}

/**
 * What was said in a trace, in order. Each call has the whole talk before it as its input, so
 * what an earlier call had already is left out.
 */
export function toThread(events: readonly TraceEvent[], texts: Texts): Turn[] {
  const turns: Turn[] = []
  const seen = new Map<string, number>()
  for (const event of events) {
    if (event.event !== '$ai_generation') continue
    const properties = texts.get(event.uuid)
    if (!properties) continue
    // The same sentence can be said twice in one talk, so they are counted.
    const own = new Map<string, number>()
    const add = (message: Message) => {
      const key = JSON.stringify([message.role === 'model' ? 'assistant' : message.role, message.parts])
      const count = (own.get(key) ?? 0) + 1
      own.set(key, count)
      if (count <= (seen.get(key) ?? 0)) return
      turns.push({ message, event, isInternal: isInternal(message) })
    }
    readMessages(properties.$ai_input, 'user').forEach(add)
    outputOf(properties).forEach(add)
    for (const [key, count] of own) seen.set(key, Math.max(count, seen.get(key) ?? 0))
  }
  return turns
}

/** What is hidden between two messages, such as "2 system prompts, 1 tool result". */
export function describeInternal(turns: readonly Turn[]): string {
  const count = (test: (message: Message) => boolean) => turns.filter(({ message }) => test(message)).length
  const names: [number, string][] = [
    [count(({ role }) => role === 'system' || role === 'developer'), 'system prompt'],
    [count(({ role, parts }) => role === 'tool' || parts.some(({ kind }) => kind === 'result')), 'tool result'],
    [count(({ role, parts }) => role !== 'tool' && parts.some(({ kind }) => kind === 'call')), 'tool call'],
  ]
  const known = names.filter(([number]) => number > 0).map(([number, name]) => `${number} ${name}${number === 1 ? '' : 's'}`)
  return known.join(', ')
}

/** The trace as text, to put it into a message or a ticket. */
export function threadText(turns: readonly Turn[]): string {
  const said = ({ parts }: Message) =>
    parts
      .map((part) => {
        if (part.kind === 'text' || part.kind === 'thinking') return part.text
        if (part.kind === 'image') return '[image]'
        const name = part.kind === 'other' ? 'data' : `${part.kind} ${part.name}`.trim()
        return `[${name}] ${JSON.stringify(part.data ?? null)}`
      })
      .join('\n')
  return turns.map(({ message }) => `${message.role}: ${said(message)}`).join('\n\n')
}

/** Whether a step has the text somewhere: in its names, its error, or in what was said. */
export function hasText(event: TraceEvent, properties: Record<string, unknown> | undefined, text: string): boolean {
  const wanted = text.trim().toLowerCase()
  if (wanted === '') return false
  const { $ai_input, $ai_output, $ai_output_choices, $ai_input_state, $ai_output_state } = properties ?? {}
  const said = properties ? JSON.stringify([$ai_input, $ai_output, $ai_output_choices, $ai_input_state, $ai_output_state]) : ''
  // As it is written in JSON: a quote or a new line has a backslash there.
  const inJson = JSON.stringify(wanted).slice(1, -1)
  const own = [event.name, event.model, event.error, event.span_id].join('\n').toLowerCase()
  return own.includes(wanted) || said.toLowerCase().includes(inJson)
}
