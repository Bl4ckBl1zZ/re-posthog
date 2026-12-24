import { Columns3, Copy, Download, Eye, Keyboard, PanelLeftClose, PanelLeftOpen, Radio } from 'lucide-react'
import type { ReactNode } from 'react'

import { useCurrentProject } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { Kbd } from '@/components/page'
import { Popover } from '@/components/popover'
import { POPUP_GROUP_LABEL } from '@/components/popup'
import { Switch } from '@/components/switch'
import { Tooltip } from '@/components/tooltip'
import { cx } from '@/lib/cx'
import { formatNumber } from '@/lib/format'

import { TimeZoneChoice } from './time-zone'

/** The line above a list: what it shows at the left, how at the right. */
export function DisplayBar({ children, actions }: { children: ReactNode; actions?: ReactNode }) {
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5 border-b border-line px-2 py-1.5">
      {children}
      {actions && <div className="ml-auto flex flex-wrap items-center gap-1">{actions}</div>}
    </div>
  )
}

export function RailToggle({ isOpen, onChange }: { isOpen: boolean; onChange: (isOpen: boolean) => void }) {
  return (
    <IconButton
      size="sm"
      label={isOpen ? 'Hide filters' : 'Show filters'}
      aria-expanded={isOpen}
      icon={isOpen ? <PanelLeftClose size={14} aria-hidden /> : <PanelLeftOpen size={14} aria-hidden />}
      onClick={() => onChange(!isOpen)}
    />
  )
}

export function LiveTail({ isOn, reason, onChange }: { isOn: boolean; reason: string | null; onChange: (isOn: boolean) => void }) {
  const button = (
    <Button
      size="sm"
      aria-pressed={isOn}
      aria-disabled={reason !== null || undefined}
      icon={<Radio size={14} className={cx(isOn && 'animate-pulse text-success')} aria-hidden />}
      onClick={() => reason === null && onChange(!isOn)}
    >
      Live tail
    </Button>
  )
  return reason === null ? button : <Tooltip content={reason}>{button}</Tooltip>
}

export function ViewSettings({ isWrapped, onWrap }: { isWrapped: boolean; onWrap: (isWrapped: boolean) => void }) {
  const { team } = useCurrentProject()
  return (
    <Popover align="end" label="View settings" trigger={<IconButton size="sm" label="View settings" icon={<Eye size={14} aria-hidden />} />}>
      <div className="flex w-64 flex-col gap-3 p-1">
        <Switch label="Wrap log lines" checked={isWrapped} onChange={onWrap} />
        <TimeZoneChoice projectZone={team.timezone} />
      </div>
    </Popover>
  )
}

export const ColumnsButton = ({ onClick }: { onClick: () => void }) => (
  <Button size="sm" icon={<Columns3 size={14} aria-hidden />} onClick={onClick}>
    Configure columns
  </Button>
)

export function ExportMenu({
  selected,
  total,
  isSaving,
  onCopySelected,
  onSaveSelected,
  onSaveAll,
}: {
  selected: number
  total: number | undefined
  isSaving: boolean
  onCopySelected: () => void
  onSaveSelected: () => void
  onSaveAll: () => void
}) {
  return (
    <Menu align="end" trigger={<IconButton size="sm" label="Export" loading={isSaving} icon={<Download size={14} aria-hidden />} />}>
      <div role="presentation" className={POPUP_GROUP_LABEL}>
        Selected logs ({formatNumber(selected)})
      </div>
      <MenuItem icon={<Copy size={14} aria-hidden />} disabled={selected === 0} onSelect={onCopySelected}>
        Copy to clipboard
      </MenuItem>
      <MenuItem icon={<Download size={14} aria-hidden />} disabled={selected === 0} onSelect={onSaveSelected}>
        Export selected as CSV
      </MenuItem>
      <MenuSeparator />
      <div role="presentation" className={POPUP_GROUP_LABEL}>
        All matching logs{total === undefined ? '' : ` (${formatNumber(total)})`}
      </div>
      <MenuItem icon={<Download size={14} aria-hidden />} disabled={total === 0} onSelect={onSaveAll}>
        Export as CSV
      </MenuItem>
    </Menu>
  )
}

const KEYS: [keys: string[], what: string][] = [
  [['↑', '↓'], 'Navigate'],
  [['j', 'k'], 'Navigate'],
  [['Enter'], 'Expand'],
  [['Space'], 'Select'],
  [['p'], 'Prettify'],
  [['h', 'l'], 'Scroll to the side'],
  [['r'], 'Refresh'],
  [['Esc'], 'Close'],
]

export function Legend() {
  return (
    <Popover align="end" label="Shortcuts" trigger={<IconButton size="sm" label="Shortcuts" icon={<Keyboard size={14} aria-hidden />} />}>
      <dl className="flex w-56 flex-col gap-1.5 p-1">
        {KEYS.map(([keys, what]) => (
          <div key={keys.join()} className="flex items-center justify-between">
            <dt>{what}</dt>
            <dd className="flex gap-1">
              {keys.map((key) => (
                <Kbd key={key}>{key}</Kbd>
              ))}
            </dd>
          </div>
        ))}
      </dl>
    </Popover>
  )
}
