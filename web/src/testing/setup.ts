import { cleanup, configure } from '@testing-library/react'
import { afterEach, vi } from 'vitest'

import { sessionIsBack } from '@/app/session-end'

// The first test of a file also loads the code of its page, which takes over a second on a busy machine.
configure({ asyncUtilTimeout: 5000 })

// Tests never use the network. Without this, what a page asks for when its test is already over goes to
// a real port of this computer.
globalThis.fetch = (input) => {
  const url = input instanceof Request ? input.url : String(input)
  return Promise.reject(new TypeError(`No fake server answers ${url}. Did the test end, or miss startMock()?`))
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
