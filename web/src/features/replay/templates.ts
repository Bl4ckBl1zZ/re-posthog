import type { Filters } from './filters'

interface Field {
  key: string
  label: string
  placeholder: string
}

export interface Template {
  key: string
  name: string
  description: string
  /** What must be said before it can be used. */
  fields: readonly Field[]
  /** With the answers, all of them given. */
  toFilters: (answers: Record<string, string>) => Partial<Filters>
}

const PAGE = { key: 'page', label: 'Address contains', placeholder: '/pricing' } as const
const EVENT = { key: 'event', label: 'Event', placeholder: 'signed_up' } as const

const onPage = (text: string | undefined): Partial<Filters> => ({ properties: [{ type: 'event', key: '$current_url', operator: 'icontains', value: text ?? '' }] })
const withEvent = (name: string | undefined): Partial<Filters> => ({ events: name ? [name] : undefined })

/** What people often look for. */
export const TEMPLATES: readonly Template[] = [
  {
    key: 'signup',
    name: 'Signup flow',
    description: 'How people sign up, and where they get stuck.',
    fields: [{ ...PAGE, label: 'Address of the signup page', placeholder: '/signup' }],
    toFilters: ({ page }) => onPage(page),
  },
  {
    key: 'pricing',
    name: 'Pricing page',
    description: 'What people look at before they decide.',
    fields: [{ ...PAGE, label: 'Address of the pricing page' }],
    toFilters: ({ page }) => onPage(page),
  },
  {
    key: 'upgrade',
    name: 'Upgrade or subscribe flow',
    description: 'Whether paying goes smoothly.',
    fields: [{ ...PAGE, label: 'Address of the page to upgrade', placeholder: '/upgrade' }],
    toFilters: ({ page }) => onPage(page),
  },
  {
    key: 'onboarding',
    name: 'Onboarding flow',
    description: 'The first steps of new people.',
    fields: [{ ...PAGE, label: 'Address of the onboarding', placeholder: '/onboarding' }],
    toFilters: ({ page }) => onPage(page),
  },
  {
    key: 'feature',
    name: 'Feature usage',
    description: 'How people use one feature.',
    fields: [{ ...EVENT, label: 'Event of the feature', placeholder: 'feature_used' }],
    toFilters: ({ event }) => withEvent(event),
  },
  {
    key: 'purchase',
    name: 'Purchase flow',
    description: 'What happens before and after somebody buys.',
    fields: [{ ...EVENT, label: 'Event of a purchase', placeholder: 'purchase' }],
    toFilters: ({ event }) => withEvent(event),
  },
  {
    key: 'search',
    name: 'Product search',
    description: 'Whether people find what they look for.',
    fields: [{ ...EVENT, label: 'Event of a search', placeholder: 'searched' }],
    toFilters: ({ event }) => withEvent(event),
  },
  {
    key: 'rageclicks',
    name: 'Rage clicks',
    description: 'Somebody clicks again and again, as nothing happens.',
    fields: [],
    toFilters: () => ({ events: ['$rageclick'] }),
  },
  {
    key: 'scattershot',
    name: 'Scattershot',
    description: 'All recordings of the last days, to see where people get stuck.',
    fields: [],
    toFilters: () => ({ order: 'start_time', direction: 'desc' }),
  },
  {
    key: 'person',
    name: 'Person property',
    description: 'People with something in common, such as a plan.',
    fields: [
      { key: 'property', label: 'Property', placeholder: 'plan' },
      { key: 'value', label: 'Value', placeholder: 'pro' },
    ],
    toFilters: ({ property = '', value = '' }) => ({ properties: [{ type: 'person', key: property, operator: 'exact', value: [value] }] }),
  },
  {
    key: 'mobile',
    name: 'Mobile devices',
    description: 'How it works on a small screen.',
    fields: [],
    toFilters: () => ({ properties: [{ type: 'event', key: '$device_type', operator: 'exact', value: ['Mobile'] }] }),
  },
  {
    key: 'active',
    name: 'Most active users',
    description: 'The recordings in which the most is done.',
    fields: [],
    toFilters: () => ({ order: 'activity_score', direction: 'desc' }),
  },
]
