import { useRouter } from '@tanstack/react-router'
import type { ComponentProps, MouseEvent } from 'react'

/**
 * A link to an address of the app that is only known as text. Opens without loading the app again, and in a
 * new tab when asked to. Where the page is known, use `Link`, which checks the address.
 */
export function AppLink({ href, onClick, ...props }: ComponentProps<'a'> & { href: string }) {
  const router = useRouter()
  const go = (event: MouseEvent<HTMLAnchorElement>) => {
    onClick?.(event)
    const isPlain = event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey
    if (event.defaultPrevented || !isPlain || !href.startsWith('/') || href.startsWith('//')) return
    event.preventDefault()
    router.history.push(href)
  }
  return <a {...props} href={href} onClick={go} />
}
