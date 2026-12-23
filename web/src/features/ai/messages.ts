/** A part of what was said, from any provider. */
export type Part =
  | { kind: 'text'; text: string }
  | { kind: 'thinking'; text: string }
  | { kind: 'image'; url: string }
  | { kind: 'call'; name: string; data: unknown }
  | { kind: 'result'; name: string; data: unknown }
  | { kind: 'other'; data: unknown }

export interface Message {
  role: string
  parts: Part[]
}

type Json = Record<string, unknown>
const isObject = (value: unknown): value is Json => typeof value === 'object' && value !== null && !Array.isArray(value)
const text = (value: unknown) => (typeof value === 'string' ? value : '')

/** Arguments of tools often come as JSON in a text. */
export function parsed(value: unknown): unknown {
  if (typeof value !== 'string' || !/^\s*[[{]/.test(value)) return value
  try {
    return JSON.parse(value)
  } catch {
    return value
  }
}

function toPart(item: unknown): Part {
  if (typeof item === 'string') return { kind: 'text', text: item }
  if (!isObject(item)) return { kind: 'other', data: item }
  const type = text(item.type)
  if (isObject(item.functionCall)) return { kind: 'call', name: text(item.functionCall.name), data: item.functionCall.args }
  if (isObject(item.functionResponse)) {
    return { kind: 'result', name: text(item.functionResponse.name), data: item.functionResponse.response }
  }
  if (isObject(item.function)) return { kind: 'call', name: text(item.function.name), data: parsed(item.function.arguments) }
  switch (type) {
    case 'tool_use':
    case 'tool-call':
    case 'tool_call':
    case 'function_call':
      return {
        kind: 'call',
        name: text(item.name ?? item.toolName),
        data: parsed(item.input ?? item.arguments ?? item.args),
      }
    case 'tool_result':
    case 'tool-result':
    case 'tool_call_response':
    case 'function_call_output':
      return {
        kind: 'result',
        name: text(item.toolName ?? item.name),
        data: parsed(item.content ?? item.output ?? item.result ?? item.response),
      }
    case 'thinking':
    case 'reasoning':
      return { kind: 'thinking', text: text(item.thinking ?? item.text ?? item.content) }
    case 'image_url':
    case 'image':
    case 'input_image': {
      const source = isObject(item.source) ? item.source : {}
      const data = text(source.data)
      const url = isObject(item.image_url) ? text(item.image_url.url) : text(item.image_url ?? source.url)
      const address = data ? `data:${text(source.media_type) || 'image/png'};base64,${data}` : url
      // Never an address of somebody else's server: opening a trace must not tell them.
      return address.startsWith('data:image/') ? { kind: 'image', url: address } : { kind: 'other', data: item }
    }
  }
  const said = item.text ?? item.content
  return typeof said === 'string' ? { kind: 'text', text: said } : { kind: 'other', data: item }
}

function toMessage(item: unknown, role: string): Message {
  if (!isObject(item)) return { role, parts: [toPart(item)] }
  const inner = isObject(item.message) ? item.message : item
  const content = inner.content ?? inner.parts
  const calls = Array.isArray(inner.tool_calls) ? inner.tool_calls : []
  const own = text(inner.role) || role
  if (content === undefined && calls.length === 0) return { role: own, parts: [toPart(inner)] }
  const parts = Array.isArray(content) ? content.map(toPart) : content == null || content === '' ? [] : [toPart(content)]
  if (own === 'tool' && parts.every(({ kind }) => kind === 'text')) {
    return { role: own, parts: [{ kind: 'result', name: text(inner.name), data: parsed(content) }] }
  }
  return { role: own, parts: [...parts, ...calls.map(toPart)] }
}

/** `$ai_input` and `$ai_output_choices` in the shapes of OpenAI, Anthropic, Gemini, OpenTelemetry and the AI SDK. */
export function readMessages(value: unknown, role: 'user' | 'assistant'): Message[] {
  let list = parsed(value)
  if (list == null || list === '') return []
  if (isObject(list) && Array.isArray(list.choices)) list = list.choices
  else if (isObject(list) && Array.isArray(list.messages)) list = list.messages
  return (Array.isArray(list) ? list : [list]).map((item) => toMessage(item, role))
}
