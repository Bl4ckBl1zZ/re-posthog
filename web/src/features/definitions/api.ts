import { usePages } from '@/api/pages'
import { projectPath, request } from '@/api/request'

export type PropertyType = 'String' | 'Numeric' | 'Boolean' | 'DateTime' | 'Duration'
export type PropertyOwner = 'event' | 'person' | 'group' | 'session'

interface Definition {
  id: string
  name: string
  description: string
  tags: string[]
  /** Someone checked that this is right. */
  verified: boolean
  /** Left out of the pickers. */
  hidden: boolean
}

export interface EventDefinition extends Definition {
  created_at: string | null
  last_seen_at: string | null
}

export interface PropertyDefinition extends Definition {
  property_type: PropertyType | null
}

export type DefinitionChange = Partial<Pick<Definition, 'description' | 'tags' | 'verified' | 'hidden'>> & {
  property_type?: PropertyType | null
}

export type Kind = 'event_definitions' | 'property_definitions'

export const definitionsKey = (teamId: number, kind: Kind) => ['definitions', teamId, kind] as const

export const useEventDefinitions = (teamId: number, search: string, type: string | null, verified: true | null) =>
  usePages<EventDefinition>(
    [...definitionsKey(teamId, 'event_definitions'), search, type, verified],
    projectPath(teamId, 'event_definitions/'),
    { search, event_type: type, verified },
  )

export const usePropertyList = (teamId: number, search: string, owner: PropertyOwner, groupTypeIndex: number | null) =>
  usePages<PropertyDefinition>(
    [...definitionsKey(teamId, 'property_definitions'), search, owner, groupTypeIndex],
    projectPath(teamId, 'property_definitions/'),
    { search, type: owner, group_type_index: groupTypeIndex },
  )

export const changeDefinition = (teamId: number, kind: Kind, id: string, change: DefinitionChange) =>
  request('PATCH', projectPath(teamId, `${kind}/${encodeURIComponent(id)}/`), { body: change })

export const deleteDefinition = (teamId: number, kind: Kind, id: string) =>
  request('DELETE', projectPath(teamId, `${kind}/${encodeURIComponent(id)}/`))
