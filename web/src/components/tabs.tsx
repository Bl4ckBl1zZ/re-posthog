import { Tabs as Base } from '@base-ui/react/tabs'
import { Info } from 'lucide-react'
import type { ReactNode } from 'react'

export interface Tab<T extends string> {
  value: T
  label: ReactNode
  /** What is in it, for those who point at it. */
  about?: string
  content: ReactNode
}

interface TabsProps<T extends string> {
  tabs: readonly Tab<T>[]
  value: T
  onChange: (value: T) => void
  label: string
}

/**
 * Switches views inside one page. Views with their own address are links instead: see
 * `SettingsLayout`.
 */
export function Tabs<T extends string>({ tabs, value, onChange, label }: TabsProps<T>) {
  return (
    <Base.Root value={value} onValueChange={(next: T) => onChange(next)}>
      <Base.List aria-label={label} className="relative flex gap-4 overflow-x-auto md:gap-8 border-b border-line">
        {tabs.map((tab) => (
          <Base.Tab
            key={tab.value}
            value={tab.value}
            title={tab.about}
            className="-mb-px h-10 shrink-0 border-b-2 border-transparent font-medium text-muted outline-offset-[-2px] hover:text-text data-active:border-accent data-active:text-accent"
          >
            {tab.about === undefined ? (
              tab.label
            ) : (
              <span className="inline-flex items-center gap-1">
                {tab.label}
                <Info size={14} aria-hidden />
              </span>
            )}
          </Base.Tab>
        ))}
      </Base.List>
      {tabs.map((tab) => (
        <Base.Panel key={tab.value} value={tab.value} className="pt-4">
          {tab.content}
        </Base.Panel>
      ))}
    </Base.Root>
  )
}
