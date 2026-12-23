import { cleanup, configure } from '@testing-library/react'
import { afterEach, vi } from 'vitest'

import { sessionIsBack } from '@/app/session-end'

// The first test of a file also loads the code of its page, which takes over a second on a busy machine.
configure({ asyncUtilTimeout: 5000 })

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  localStorage.clear()
  sessionStorage.clear()
  // What the app keeps outside of React.
  sessionIsBack()
  document.body.hidden = false
})
