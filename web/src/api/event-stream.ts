import { ApiError, type RequestOptions, send } from './request'

/** Parses server-sent events. Returns the data of each message. */
export async function* readEventStream(body: ReadableStream<Uint8Array>): AsyncGenerator<string> {
  const reader = body.pipeThrough(new TextDecoderStream() as TransformStream<Uint8Array, string>).getReader()
  let buffer = ''
  try {
    for (;;) {
      const { done, value } = await reader.read()
      if (done) return
      buffer += value.replaceAll('\r', '')
      const messages = buffer.split('\n\n')
      buffer = messages.pop() ?? ''
      for (const message of messages) {
        const data = message
          .split('\n')
          .filter((line) => line.startsWith('data:'))
          .map((line) => line.slice(5).replace(/^ /, ''))
        if (data.length > 0) yield data.join('\n')
      }
    }
  } finally {
    await reader.cancel().catch(() => undefined)
  }
}

export type StreamStatus = 'connecting' | 'open' | 'reconnecting' | 'failed'

interface StreamHandlers {
  onMessage: (data: string) => void
  onStatus: (status: StreamStatus, error?: ApiError) => void
}

const wait = (ms: number, signal: AbortSignal) =>
  new Promise<void>((resolve) => {
    const timer = setTimeout(resolve, ms)
    signal.addEventListener('abort', () => {
      clearTimeout(timer)
      resolve()
    })
  })

/** The server sends something at least every 20 seconds, if only a comment. */
const SILENCE_MS = 60_000
const MAX_WAIT_MS = 15_000

/** Copies a stream and calls `onSilence` when nothing came for a while: a dead connection says nothing. */
function watch(body: ReadableStream<Uint8Array>, onSilence: () => void): ReadableStream<Uint8Array> {
  let timer = setTimeout(onSilence, SILENCE_MS)
  return body.pipeThrough(
    new TransformStream({
      transform(chunk: Uint8Array, controller) {
        clearTimeout(timer)
        timer = setTimeout(onSilence, SILENCE_MS)
        controller.enqueue(chunk)
      },
      flush: () => clearTimeout(timer),
    }),
  )
}

/** Asking again helps when the server is busy, and not when it does not like the question. */
const isFinal = (error: unknown): error is ApiError =>
  error instanceof ApiError && error.status >= 400 && error.status < 500 && ![408, 425, 429].includes(error.status)

/**
 * Follows a stream until `signal` aborts, and reconnects when it breaks or falls silent. Stops
 * with `failed` on an answer that would be the same the next time.
 */
export async function followStream(
  path: string,
  options: RequestOptions & { signal: AbortSignal },
  { onMessage, onStatus }: StreamHandlers,
): Promise<void> {
  const { signal } = options
  let failures = 0
  onStatus('connecting')
  while (!signal.aborted) {
    let retryAfter = 0
    const connection = new AbortController()
    const close = () => connection.abort()
    signal.addEventListener('abort', close)
    try {
      const late = setTimeout(close, SILENCE_MS)
      const response = await send('GET', path, { ...options, signal: connection.signal }).finally(() => clearTimeout(late))
      if (!response.body) throw new Error('The answer has no body.')
      onStatus('open')
      const silent = new Promise<never>((_, reject) => {
        connection.signal.addEventListener('abort', () => reject(new Error('The connection was closed.')))
      })
      const messages = readEventStream(watch(response.body, close))
      for (;;) {
        const next = await Promise.race([messages.next(), silent])
        if (next.done) break
        failures = 0
        onMessage(next.value)
      }
    } catch (error) {
      if (signal.aborted) return
      if (isFinal(error)) {
        onStatus('failed', error)
        return
      }
      if (error instanceof ApiError) retryAfter = (error.retryAfter ?? 0) * 1000
    } finally {
      signal.removeEventListener('abort', close)
      close()
    }
    if (signal.aborted) return
    onStatus('reconnecting')
    await wait(Math.max(retryAfter, Math.min(1000 * 2 ** failures++, MAX_WAIT_MS)), signal)
  }
}
