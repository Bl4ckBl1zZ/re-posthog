import { useQuery } from '@tanstack/react-query'
import { Settings } from 'lucide-react'

import { LinkButton } from '@/components/button'
import { Switch } from '@/components/switch'
import { environmentQuery } from '@/features/settings/api'

/** What somebody chose last in this visit, by project. New insights start with it. */
const chosen = new Map<number, boolean>()

export const rememberedTestAccounts = (teamId: number): boolean | undefined => chosen.get(teamId)

interface TestAccountsProps {
  teamId: number
  checked: boolean
  onChange: (checked: boolean) => void
}

/** The switch for internal and test users. Without rules for them it cannot be turned on, and says why. */
export function TestAccounts({ teamId, checked, onChange }: TestAccountsProps) {
  const { data } = useQuery(environmentQuery(teamId))
  const hasRules = data === undefined || data.test_account_filters.length > 0
  return (
    <div className="flex items-start gap-2">
      <div className="min-w-0 flex-1">
        <Switch
          label="Filter out internal and test users"
          {...(!hasRules && { hint: 'Nobody has said yet who they are. Add filters for them in the settings.' })}
          checked={checked}
          disabled={!hasRules && !checked}
          onChange={(on) => {
            chosen.set(teamId, on)
            onChange(on)
          }}
        />
      </div>
      <LinkButton size="sm" variant="ghost" icon={<Settings size={14} aria-hidden />} aria-label="Settings of internal and test users" title="Settings of internal and test users" to="/project/$teamId/settings/project" hash="internal-user-filtering" params={{ teamId }} />
    </div>
  )
}
