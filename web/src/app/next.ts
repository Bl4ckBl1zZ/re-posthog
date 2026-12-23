const KEY = 'next'

/** Where to go after signing in, for links with a secret: an address would end up in the log of the server. */
export function keepNext(path: string | undefined) {
  if (path === undefined) sessionStorage.removeItem(KEY)
  else sessionStorage.setItem(KEY, path)
}

/** Gives it once. */
export function takeNext(): string | undefined {
  const next = sessionStorage.getItem(KEY) ?? undefined
  sessionStorage.removeItem(KEY)
  return next
}
