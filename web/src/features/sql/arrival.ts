/**
 * What the address had behind the `#` when the app was opened, as it was written. The router puts its own
 * form in its place before any page is there, and that has no line breaks: what comes after a comment in
 * a text of SQL would then belong to the comment. `routes.tsx` loads this file, so that it runs first.
 */
let first: { pathname: string; hash: string } | null = { pathname: window.location.pathname, hash: window.location.hash.replace(/^#/, '') }

/** Only once, and only for the page that was opened. */
export function takeArrival(pathname: string): string | null {
  if (first?.pathname !== pathname || first.hash === '') return null
  const { hash } = first
  first = null
  return hash
}
