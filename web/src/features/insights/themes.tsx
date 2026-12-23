import { queryOptions, useQuery } from '@tanstack/react-query'
import { createContext, type CSSProperties, type ReactNode, use, useMemo } from 'react'

import { type Page, projectPath, request } from '@/api/request'

/** Own colours for charts: the first is that of the first series, and so on. */
export interface ColorTheme {
  id: number
  name: string
  colors: string[]
  /** For all projects, so nobody can change it in one of them. */
  is_global: boolean
}

const path = (teamId: number, rest = '') => projectPath(teamId, `data_color_themes/${rest}`)
export const themesQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['color-themes', teamId],
    queryFn: ({ signal }) => request<Page<ColorTheme> & { default_data_theme?: number | null }>('GET', path(teamId), { signal }),
    staleTime: 5 * 60_000,
    refetchOnWindowFocus: false,
  })
export const saveTheme = (teamId: number, id: number | null, body: Pick<ColorTheme, 'name' | 'colors'>) =>
  id === null ? request<ColorTheme>('POST', path(teamId), { body }) : request<ColorTheme>('PATCH', path(teamId, `${id}/`), { body })
export const deleteTheme = (teamId: number, id: number) => request<undefined>('DELETE', path(teamId, `${id}/`))

interface Shown {
  themes: readonly Pick<ColorTheme, 'id' | 'colors'>[]
  /** Those in use here. Without them it is the look of this app. */
  colors: readonly string[] | undefined
  /** A dashboard has decided, so the insights on it do not. */
  isDecided: boolean
}
const Context = createContext<Shown>({ themes: [], colors: undefined, isDecided: false })

/** So many places the charts have at most before they start again. */
const PLACES = 24

function Colored({ value, children }: { value: Shown; children: ReactNode }) {
  const { colors } = value
  const style = useMemo(() => {
    const all = Array.from({ length: PLACES }, (_, index) => [`--chart-${index + 1}`, colors?.[index % colors.length]])
    return Object.fromEntries(all) as CSSProperties
  }, [colors])
  return (
    <Context value={value}>
      {colors ? (
        <div className="contents" style={style}>
          {children}
        </div>
      ) : (
        children
      )}
    </Context>
  )
}

interface ColorThemesProps {
  themes: Shown['themes']
  /** The one of the project. */
  usual: number | null | undefined
  children: ReactNode
}

/** Makes the themes known, and draws all charts inside with that of the project. */
export function ColorThemes({ themes, usual, children }: ColorThemesProps) {
  const value = useMemo((): Shown => ({ themes, colors: colorsOf(themes, usual), isDecided: false }), [themes, usual])
  return <Colored value={value}>{children}</Colored>
}

const NO_THEMES: Shown['themes'] = []

/** Around all pages of a project. Until the themes are there, charts have the usual colours. */
export function ProjectColors({ teamId, children }: { teamId: number; children: ReactNode }) {
  const { data } = useQuery(themesQuery(teamId))
  return (
    <ColorThemes themes={data?.results ?? NO_THEMES} usual={data?.default_data_theme}>
      {children}
    </ColorThemes>
  )
}

const colorsOf = (themes: Shown['themes'], id: unknown) => {
  const colors = themes.find((theme) => theme.id === id)?.colors
  return colors && colors.length > 0 ? colors : undefined
}

/** Draws the charts inside with a theme. One that does not exist changes nothing. */
export function WithTheme({ id, decides = false, children }: { id: unknown; decides?: boolean; children: ReactNode }) {
  const around = use(Context)
  const value = useMemo((): Shown | null => {
    const colors = around.isDecided ? undefined : colorsOf(around.themes, id)
    return colors ? { themes: around.themes, colors, isDecided: decides } : null
  }, [around, id, decides])
  return value ? <Colored value={value}>{children}</Colored> : children
}

/** Own colours that the charts here are drawn with. */
export const useOwnColors = (): readonly string[] | undefined => use(Context).colors
