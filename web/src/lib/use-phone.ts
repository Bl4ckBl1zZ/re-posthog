import { useSyncExternalStore } from 'react'

const media = () => window.matchMedia('(max-width: 639px)')

function subscribe(listener: () => void) {
  const query = media()
  query.addEventListener('change', listener)
  return () => query.removeEventListener('change', listener)
}

/** True below the `sm` size of Tailwind. For what CSS alone cannot do. */
export const useIsPhone = () => useSyncExternalStore(subscribe, () => media().matches)
