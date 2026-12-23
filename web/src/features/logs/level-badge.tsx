import { Badge } from '@/components/badge'

const TONES: Record<string, 'danger' | 'warning' | undefined> = { fatal: 'danger', error: 'danger', warn: 'warning' }

export function LevelBadge({ level }: { level: string }) {
  const tone = TONES[level]
  return <Badge {...(tone && { tone })}>{level}</Badge>
}
