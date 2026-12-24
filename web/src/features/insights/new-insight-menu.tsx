import { Popover as Base } from '@base-ui/react/popover'
import { Link, useNavigate } from '@tanstack/react-router'
import { Plus } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { POPUP } from '@/components/popup'
import { cx } from '@/lib/cx'
import { useShortcut } from '@/lib/shortcuts'

import { BY_KEY, type Card, SECTIONS, searchOf } from './kinds'
import { Sketch } from './sketches'

const CARD =
  'flex flex-col overflow-hidden rounded-md border border-line bg-surface transition-[translate,border-color,box-shadow] duration-100 hover:-translate-y-0.5 hover:border-accent hover:shadow-popup focus-visible:border-accent'

function KindCard({ card, dashboard, onGo }: { card: Card; dashboard?: number | undefined; onGo?: (() => void) | undefined }) {
  const teamId = useTeamId()
  const { id, name, text, icon: Icon } = card
  const content = (
    <>
      <span className="block shrink-0 border-b border-line bg-sunken">
        <Sketch id={id} />
      </span>
      <span className="flex flex-1 flex-col gap-0.5 p-2">
        <span className="flex items-center gap-1.5 font-semibold whitespace-nowrap">
          <Icon size={14} aria-hidden className="shrink-0 text-muted" />
          {name}
        </span>
        <span className="line-clamp-2 min-h-8 text-xs leading-4 text-muted">{text}</span>
      </span>
    </>
  )
  const props = { className: CARD, ...(onGo && { onClick: onGo }) }
  return id === 'SQL' ? (
    <Link {...props} to="/project/$teamId/sql" params={{ teamId }}>
      {content}
    </Link>
  ) : (
    <Link {...props} to="/project/$teamId/insights/new" params={{ teamId }} search={{ ...searchOf(id), dashboard }}>
      {content}
    </Link>
  )
}

/** All kinds of insights as cards, by the question that they answer. */
export function KindCards({ dashboard, onGo }: { dashboard?: number | undefined; onGo?: () => void }) {
  return (
    <div className="grid gap-x-6 gap-y-5 lg:grid-cols-2">
      {SECTIONS.map(({ title, text, cards }) => (
        <section key={title} aria-label={title} className="flex flex-col gap-2.5">
          <div>
            <h2 className="truncate font-semibold">{title}</h2>
            <p className="truncate text-xs text-muted">{text}</p>
          </div>
          <div className="grid grid-cols-3 gap-2">
            {cards.map((card) => (
              <KindCard key={card.id} card={card} dashboard={dashboard} onGo={onGo} />
            ))}
          </div>
        </section>
      ))}
    </div>
  )
}

/** "New", with every kind. Its keys work wherever the button is. */
export function NewInsightButton() {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const [open, setOpen] = useState(false)
  useShortcut('mod+alt+n', 'New insight', () => setOpen(true), { group: 'Insights' })
  return (
    <>
      {BY_KEY.map((card, index) => (
        <KindKey
          key={card.id}
          keys={`mod+alt+${index + 1}`}
          label={`New ${card.name === 'SQL' ? 'SQL insight' : card.name.toLowerCase()}`}
          onPress={() =>
            void (card.id === 'SQL'
              ? navigate({ to: '/project/$teamId/sql', params: { teamId } })
              : navigate({ to: '/project/$teamId/insights/new', params: { teamId }, search: searchOf(card.id) }))
          }
        />
      ))}
      <Base.Root open={open} onOpenChange={setOpen}>
        <Base.Trigger
          render={
            <Button variant="primary" icon={<Plus size={14} aria-hidden />}>
              New
            </Button>
          }
        />
        <Base.Portal>
          <Base.Positioner align="end" sideOffset={4} collisionPadding={8} className="z-50">
            <Base.Popup aria-label="New insight" className={cx(POPUP, 'max-h-(--available-height) w-[min(58rem,calc(100vw-1rem))] overflow-y-auto p-4')}>
              <KindCards onGo={() => setOpen(false)} />
            </Base.Popup>
          </Base.Positioner>
        </Base.Portal>
      </Base.Root>
    </>
  )
}

function KindKey({ keys, label, onPress }: { keys: string; label: string; onPress: () => void }) {
  useShortcut(keys, label, onPress, { group: 'Insights' })
  return null
}
