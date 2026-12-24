import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import type { PropertyFilter } from '@/components/property-filter'
import { searchFlag, searchJson, searchNumber, searchOneOf, searchText } from '@/lib/search'

import type { AnswerFilter } from './api'
import type { Status, SurveyType } from './model'

/** Under it, the browser keeps what the list showed last, for the way back from a survey. */
export const WAY_BACK = 'surveys-last'
/** Sent with every answer. */
export const ANSWERED = [{ value: 'survey sent', label: 'Somebody answers' }] as const

export type ListTab = 'active' | 'archived' | 'notifications' | 'history' | 'settings'

export interface ListSearch {
  tab?: Exclude<ListTab, 'active'> | undefined
  search?: string | undefined
  type?: SurveyType | undefined
  status?: Status | undefined
  created_by?: string | undefined
}

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'surveys',
  validateSearch: (search: Record<string, unknown>): ListSearch => ({
    tab: searchOneOf(search.tab, ['archived', 'notifications', 'history', 'settings']),
    search: searchText(search.search),
    type: searchOneOf(search.type, ['popover', 'widget', 'external_survey', 'api']),
    status: searchOneOf(search.status, ['draft', 'running', 'complete']),
    created_by: searchText(search.created_by),
  }),
  component: lazyRouteComponent(() => import('./surveys-page'), 'SurveysPage'),
})

const EDITORS = ['guided', 'full'] as const
export type Editor = (typeof EDITORS)[number]
/** The steps of the guide after the template. */
export const STEPS = ['questions', 'where', 'when', 'look'] as const
export type Step = (typeof STEPS)[number]

export interface EditorSearch {
  editor?: Editor | undefined
  step?: Step | undefined
}

const editorSearch = (search: Record<string, unknown>): EditorSearch => ({
  editor: searchOneOf(search.editor, EDITORS),
  step: searchOneOf(search.step, STEPS),
})

export interface NewSearch extends EditorSearch {
  /** Id of a template. */
  template?: string | undefined
  /** Id of the feature flag whose people it is for, and perhaps one of its variants. Links of flags have them. */
  flag?: number | undefined
  variant?: string | undefined
}

const create = createRoute({
  getParentRoute: () => projectRoute,
  path: 'surveys/new',
  validateSearch: (search: Record<string, unknown>): NewSearch => ({
    ...editorSearch(search),
    template: searchText(search.template),
    flag: searchNumber(search.flag),
    variant: searchText(search.variant),
  }),
  component: lazyRouteComponent(() => import('./editor-page'), 'NewSurveyPage'),
})

export const TABS = ['summary', 'responses', 'notifications', 'history'] as const
export type SurveyTab = (typeof TABS)[number]

export interface SurveySearch {
  tab?: SurveyTab | undefined
  from?: string | undefined
  to?: string | undefined
  /** What the results are filtered by. */
  filters?: PropertyFilter[] | undefined
  answers?: AnswerFilter[] | undefined
  /** Also those that were left out of the results. */
  archived?: boolean | undefined
}

const isListWith =
  <Item,>(...keys: string[]) =>
  (value: unknown): value is Item[] =>
    Array.isArray(value) &&
    value.length > 0 &&
    value.every((item: unknown) => typeof item === 'object' && item !== null && keys.every((key) => key in item))

const one = createRoute({
  getParentRoute: () => projectRoute,
  path: 'surveys/$surveyId',
  validateSearch: (search: Record<string, unknown>): SurveySearch => ({
    tab: searchOneOf(search.tab, TABS),
    from: searchText(search.from),
    to: searchText(search.to),
    filters: searchJson(search.filters, isListWith<PropertyFilter>('key', 'type')),
    answers: searchJson(search.answers, isListWith<AnswerFilter>('question_id', 'operator')),
    archived: searchFlag(search.archived),
  }),
  component: lazyRouteComponent(() => import('./survey-page'), 'SurveyPage'),
})

const edit = createRoute({
  getParentRoute: () => projectRoute,
  path: 'surveys/$surveyId/edit',
  validateSearch: editorSearch,
  component: lazyRouteComponent(() => import('./editor-page'), 'EditSurveyPage'),
})

export const routes = [list, create, one, edit] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    surveys: typeof routes
  }
}
