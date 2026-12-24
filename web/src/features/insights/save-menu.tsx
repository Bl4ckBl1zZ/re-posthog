import { ChevronDown } from 'lucide-react'

import { Button, IconButton } from '@/components/button'
import { Menu, MenuItem } from '@/components/menu'

export type AfterSave = 'view' | 'edit' | 'dashboards'

interface SaveMenuProps {
  /** Exists on the server already. */
  isSaved: boolean
  isChanged: boolean
  isSaving: boolean
  /** A new insight that goes on a dashboard at once. */
  forDashboard: boolean
  /** Why it cannot be saved now. */
  problem: string | null
  onSave: (after: AfterSave) => void
  onSaveAs: () => void
}

/** "Save", and behind its arrow the other ways to do it. */
export function SaveMenu({ isSaved, isChanged, isSaving, forDashboard, problem, onSave, onSaveAs }: SaveMenuProps) {
  const isDone = isSaved && !isChanged
  const isOff = isDone || problem !== null
  return (
    <span className="inline-flex gap-px">
      <Button
        variant="primary"
        disabled={isDone}
        loading={isSaving}
        {...(!isDone && problem !== null && { disabledReason: problem })}
        onClick={() => onSave('view')}
      >
        {isDone ? 'No changes' : forDashboard ? 'Save & add to dashboard' : 'Save'}
      </Button>
      <Menu align="end" trigger={<IconButton variant="primary" label="Other ways to save" disabled={isSaving || (isOff && !isSaved)} icon={<ChevronDown size={14} aria-hidden />} />}>
        {!isOff && <MenuItem onSelect={() => onSave('edit')}>{forDashboard ? 'Save, add to dashboard & continue editing' : 'Save & continue editing'}</MenuItem>}
        {!isOff && isSaved && <MenuItem onSelect={() => onSave('dashboards')}>Save & add to dashboard…</MenuItem>}
        {isSaved && (
          <MenuItem disabled={problem !== null} onSelect={onSaveAs}>
            Save as…
          </MenuItem>
        )}
      </Menu>
    </span>
  )
}
