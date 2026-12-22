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

/**
 * Follows a stream until `signal` aborts, and reconnects when it breaks. Stops with
 * `failed` on a 4xx answer, because asking again would not help.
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
    try {
      const response = await send('GET', path, options)
      if (!response.body) throw new Error('The answer has no body.')
      onStatus('open')
      for await (const data of readEventStream(response.body)) {
        failures = 0
        onMessage(data)
      }
    } catch (error) {
      if (signal.aborted) return
      if (error instanceof ApiError && error.status >= 400 && error.status < 500) {
        onStatus('failed', error)
        return
      }
    }
    if (signal.aborted) return
    onStatus('reconnecting')
    await wait(Math.min(1000 * 2 ** failures++, 15_000), signal)
  }
}
