import { personsExportUrl } from '@/features/persons/api'
import { download } from '@/lib/download'

/** The persons that are in a cohort. */
export const membersFilter = (id: number) => ({ type: 'cohort' as const, key: 'id', value: id, operator: 'in' as const })

/** For the list of recordings: those of its persons. */
export const recordingsOf = (id: number) => ({ properties: [membersFilter(id)] })

export const exportMembers = (teamId: number, id: number) => download(personsExportUrl(teamId, { filters: [membersFilter(id)] }))
