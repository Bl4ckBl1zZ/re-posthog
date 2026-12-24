import { type Level, LEVELS } from '@/features/auth/api'

export const LEVEL_OPTIONS = [
  { value: '1', level: LEVELS.member, label: 'Member', description: 'Uses projects and changes what is in them' },
  { value: '8', level: LEVELS.admin, label: 'Administrator', description: 'Also manages people, projects and settings' },
  { value: '15', level: LEVELS.owner, label: 'Owner', description: 'Also manages owners and deletes the organisation' },
] as const
export type LevelValue = (typeof LEVEL_OPTIONS)[number]['value']

export const toValue = (level: number) => String(level) as LevelValue
export const toLevel = (value: LevelValue) => Number(value) as Level
export const levelLabel = (level: number) => LEVEL_OPTIONS.find((option) => option.level === level)?.label ?? String(level)
