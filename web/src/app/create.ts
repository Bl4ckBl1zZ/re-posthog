import {
  ChartArea,
  ChartLine,
  ChartNoAxesColumnIncreasing,
  Funnel,
  type LucideIcon,
  MessageSquareText,
  Repeat,
  Route,
  SquareTerminal,
} from 'lucide-react'

import { KINDS } from './kinds'

export interface NewThing {
  label: string
  icon: LucideIcon
  /** Below the project. */
  path: string
  keywords: string
}

const INSIGHTS: [type: string, label: string, icon: LucideIcon, keywords: string][] = [
  ['TRENDS', 'trend', ChartLine, 'line chart numbers over time'],
  ['FUNNELS', 'funnel', Funnel, 'conversion steps'],
  ['RETENTION', 'retention', Repeat, 'come back returning'],
  ['PATHS', 'paths', Route, 'journeys flow'],
  ['STICKINESS', 'stickiness', ChartNoAxesColumnIncreasing, 'how often days'],
  ['LIFECYCLE', 'lifecycle', ChartArea, 'new returning dormant'],
]

export const NEW_INSIGHTS = INSIGHTS.map(
  ([type, name, icon, keywords]): NewThing => ({ label: `New ${name} insight`, icon, path: `insights/new?type=${type}`, keywords: `create chart graph ${keywords}` }),
)

/** Everything that can be made, for the palette and the menus of folders. */
export const NEW_THINGS: NewThing[] = [
  ...KINDS.flatMap(({ one, icon, create, type, aliases = [] }) =>
    create === undefined ? [] : [{ label: `New ${one.toLowerCase()}`, icon, path: create, keywords: `create ${type} ${aliases.join(' ')}` }],
  ),
  { label: 'New annotation', icon: MessageSquareText, path: 'annotations?new=true', keywords: 'create note release' },
  { label: 'New SQL query', icon: SquareTerminal, path: 'sql?new=true', keywords: 'create hogql editor blank' },
]
