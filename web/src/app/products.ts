import type { LucideIcon } from 'lucide-react'

import { type FeatureNav, NAV_GROUPS, type NavItem } from './nav'
import type { StarredItem, Thing } from './api'
import { iconOf } from './kinds'

/** The part of a sidebar address below the project: `dashboard` or `data-management/events`. */
export const pathOf = (item: Pick<NavItem, 'to'>) => item.to.replace('/project/$teamId/', '')

/** A page of the sidebar as something to star. */
export const starOf = (item: Pick<NavItem, 'to' | 'label'>): Omit<StarredItem, 'id'> => {
  const path = pathOf(item)
  return { type: 'page', ref: path, name: item.label, href: path }
}

export const itemsOf = (features: FeatureNav[], isInstanceAdmin: boolean) =>
  features.flatMap(({ items }) => items).filter((item) => !item.instanceAdmin || isInstanceAdmin)

/** All pages that can be starred. */
export const PRODUCTS = NAV_GROUPS.flatMap(({ features }) => itemsOf(features, false))

const BY_PATH = new Map(PRODUCTS.map((item) => [pathOf(item), item] as const))
export const productAt = (path: string): NavItem | undefined => BY_PATH.get(path)

/** The page of the sidebar that an address below the project belongs to, also for a page inside of it. */
export function productOf(path: string): NavItem | undefined {
  const [page = ''] = path.split(/[?#]/)
  const parts = page.split('/').filter(Boolean)
  for (let length = parts.length; length > 0; length--) {
    const found = BY_PATH.get(parts.slice(0, length).join('/'))
    if (found) return found
  }
  return PRODUCTS.find(({ covers = [] }) => covers.some((begin) => page.startsWith(begin)))
}

/** As it looks in the sidebar now: a page may have got another name or icon since it was starred. */
export function lookOf({ type, ref, name }: Thing & { name: string }): { name: string; icon: LucideIcon } {
  const page = type === 'page' ? productAt(ref) : undefined
  return page ? { name: page.label, icon: page.icon } : { name: name || 'Untitled', icon: iconOf(type) }
}
