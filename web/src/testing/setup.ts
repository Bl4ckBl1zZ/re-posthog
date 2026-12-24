import { cleanup, configure } from '@testing-library/react'
import { afterEach, vi } from 'vitest'

import { sessionIsBack } from '@/app/session-end'

// The first test of a file also loads the code of its page, which takes seconds on a busy machine.
configure({ asyncUtilTimeout: 10_000 })

// Tests never use the network. Without this, what a page asks for when its test is already over goes to
// a real port of this computer.
globalThis.fetch = (input) => {
  const url = input instanceof Request ? input.url : String(input)
  return Promise.reject(new TypeError(`No fake server answers ${url}. Did the test end, or miss startMock()?`))
}

// Browsers tell about a new selection a moment later, happy-dom at once, in the middle of an update of the SQL editor.
const dispatch = document.dispatchEvent.bind(document)
document.dispatchEvent = (event) => {
  if (event.type !== 'selectionchange') return dispatch(event)
  queueMicrotask(() => dispatch(event))
  return true
}

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  localStorage.clear()
  sessionStorage.clear()
  // What the app keeps outside of React.
  sessionIsBack()
  document.body.hidden = false
})
