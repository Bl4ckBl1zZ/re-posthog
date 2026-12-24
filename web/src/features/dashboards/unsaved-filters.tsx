import { ChevronDown } from 'lucide-react'

import { Button } from '@/components/button'
import { Popover } from '@/components/popover'
import { plural } from '@/lib/format'

interface UnsavedFiltersProps {
  /** One line for each filter that is not as it is saved. */
  changes: readonly string[]
  /** The tiles wait for a click, since there are many. Not given where they do not. */
  onPreview?: (() => void) | undefined
  onDiscard: () => void
  onSave: () => void
  saving: boolean
}

/** Says what of the filters only this address has, and what can be done with that. */
export function UnsavedFilters({ changes, onPreview, onDiscard, onSave, saving }: UnsavedFiltersProps) {
  if (changes.length === 0 && !onPreview) return null
  return (
    <div role="group" aria-label="Unsaved filters" className="flex flex-wrap items-center gap-2">
      {changes.length > 0 && (
        <Popover
          label="What is not saved"
          trigger={
            <Button variant="ghost">
              {plural(changes.length, 'unsaved filter')}
              <ChevronDown size={14} aria-hidden />
            </Button>
          }
        >
          <div className="flex max-w-80 flex-col gap-2 p-3">
            <p className="text-muted">Only you see these. The address has them, so you can send it to others.</p>
            <ul className="list-disc pl-4 wrap-anywhere">
              {changes.map((change) => (
                <li key={change}>{change}</li>
              ))}
            </ul>
          </div>
        </Popover>
      )}
      {onPreview && <Button onClick={onPreview}>Preview</Button>}
      {changes.length > 0 && (
        <>
          <Button onClick={onDiscard}>Discard</Button>
          <Button loading={saving} onClick={onSave}>
            Save filters
          </Button>
        </>
      )}
    </div>
  )
}
