import { ArrowLeftRight, ChartLine, ChartPie, Database, Filter, Globe, Hash, Layers, type LucideIcon, Magnet, Repeat, Route, Table } from 'lucide-react'

import type { InsightType } from './query'

/** The picture of each kind, the same in the menu, the list and the tabs. */
export const ICONS: Record<InsightType, LucideIcon> = {
  TRENDS: ChartLine,
  FUNNELS: Filter,
  RETENTION: Repeat,
  PATHS: Route,
  STICKINESS: Magnet,
  LIFECYCLE: ArrowLeftRight,
  SQL: Database,
  JSON: Layers,
}

export type CardId = InsightType | 'BoldNumber' | 'ActionsTable' | 'ActionsPie' | 'WorldMap'

export interface Card {
  id: CardId
  name: string
  text: string
  icon: LucideIcon
}

const TRENDS: Card = { id: 'TRENDS', name: 'Trends', text: 'How metrics change over time.', icon: ICONS.TRENDS }
const FUNNELS: Card = { id: 'FUNNELS', name: 'Funnels', text: 'Conversion through several steps.', icon: ICONS.FUNNELS }
const RETENTION: Card = { id: 'RETENTION', name: 'Retention', text: 'How many people come back later.', icon: ICONS.RETENTION }
const PATHS: Card = { id: 'PATHS', name: 'Paths', text: 'The ways that people take through your product.', icon: ICONS.PATHS }
const STICKINESS: Card = { id: 'STICKINESS', name: 'Stickiness', text: 'How often people do the same again.', icon: ICONS.STICKINESS }
const LIFECYCLE: Card = { id: 'LIFECYCLE', name: 'Lifecycle', text: 'New, returning and dormant people.', icon: ICONS.LIFECYCLE }
const SQL: Card = { id: 'SQL', name: 'SQL', text: 'Ask for anything with SQL.', icon: ICONS.SQL }

export const SECTIONS: { title: string; text: string; cards: Card[] }[] = [
  { title: 'How does it change over time?', text: 'Follow a number, and see where it rises and falls.', cards: [TRENDS, STICKINESS, LIFECYCLE] },
  {
    title: 'What are the totals?',
    text: 'Add something up, and see what it is made of.',
    cards: [
      { id: 'BoldNumber', name: 'Number', text: 'One big number.', icon: Hash },
      { id: 'ActionsTable', name: 'Table', text: 'Totals in a table, the largest first.', icon: Table },
      { id: 'ActionsPie', name: 'Pie chart', text: 'Parts of a total, by a property.', icon: ChartPie },
      { id: 'WorldMap', name: 'World map', text: 'People in each country.', icon: Globe },
    ],
  },
  { title: 'How do users behave?', text: 'Steps, returns and ways through your product.', cards: [FUNNELS, RETENTION, PATHS] },
  { title: 'Build your own', text: 'Write your own query.', cards: [SQL] },
]

/** In the order of their keys, from 1. */
export const BY_KEY: Card[] = [TRENDS, FUNNELS, RETENTION, PATHS, STICKINESS, LIFECYCLE, SQL]

/** Search of the page for a new insight. SQL has a page of its own. */
export const searchOf = (id: CardId) =>
  id === 'BoldNumber' || id === 'ActionsTable' || id === 'ActionsPie' || id === 'WorldMap' ? { type: 'TRENDS' as const, display: id } : { type: id }
