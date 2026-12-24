import { Link, type LinkProps } from '@tanstack/react-router'
import { Copy, Ellipsis, ExternalLink, type LucideIcon } from 'lucide-react'
import { type ComponentProps, type MouseEvent, type ReactNode, type Ref } from 'react'

import { AppLink } from '@/components/app-link'
import { Menu, type MenuEntry, MenuItems } from '@/components/menu'
import { toast } from '@/components/toast'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'

/** What every link of the sidebar has in its menu, as in PostHog. */
export const linkEntries = (href: string): MenuEntry[] => [
  { label: 'Open in new tab', icon: <ExternalLink size={14} aria-hidden />, onSelect: () => window.open(href, '_blank', 'noopener') },
  {
    label: 'Copy link',
    icon: <Copy size={14} aria-hidden />,
    onSelect: () =>
      void copyText(new URL(href, window.location.origin).href).then(
        () => toast.success('Link copied'),
        (error: unknown) => toast.error('The link could not be copied', error instanceof Error ? error.message : undefined),
      ),
  },
]

/** The menu of a row opens with the right mouse button as well. */
export function openRowMenu(event: MouseEvent<HTMLElement>) {
  // Those who hold a key want the menu of the browser.
  const button = event.currentTarget.querySelector<HTMLElement>('[data-row-menu]')
  if (!button || event.shiftKey) return
  event.preventDefault()
  button.click()
}

/** Loads the page while the pointer is on its way. For an address with a search, which `Link` would not take, it does not. */
export function SideLink({ href, isCurrent, className, children }: { href: string; isCurrent: boolean; className: string; children: ReactNode }) {
  if (!/^\/project\/\d+\/[\w/-]+$/.test(href)) {
    return (
      <AppLink href={href} draggable={false} aria-current={isCurrent ? 'page' : undefined} className={className}>
        {children}
      </AppLink>
    )
  }
  const link = { to: href, activeOptions: { exact: true } } as LinkProps
  return (
    <Link {...link} draggable={false} aria-current={isCurrent ? 'page' : undefined} className={className}>
      {children}
    </Link>
  )
}

const LOOK =
  'flex h-7.5 min-w-0 flex-1 items-center gap-2 rounded-md px-2 text-left text-muted hover:text-text aria-[current=page]:font-medium aria-[current=page]:text-accent pointer-coarse:h-10'

interface SideRowProps extends Omit<ComponentProps<'li'>, 'onClick' | 'ref'> {
  ref?: Ref<HTMLLIElement>
  icon: LucideIcon
  label: string
  /** The whole address. */
  href?: string
  /** For a row that is no link, such as a folder. */
  onPress?: () => void
  isCurrent?: boolean
  menu?: readonly MenuEntry[]
  /** Buttons before the menu, seen when the pointer is there. */
  extra?: ReactNode
  /** Before the icon, such as an arrow or a box to tick. */
  before?: ReactNode
  /** Behind the name, such as the folder of a hit. */
  hint?: ReactNode
  isExpanded?: boolean
  /** Takes what is dragged over it. */
  isTarget?: boolean
  /** Instead of the name, such as a box to rename it. */
  editor?: ReactNode
}

/** One line of the sidebar. */
export function SideRow({
  icon: Icon, label, href, onPress, isCurrent = false, menu, extra, before, hint, isExpanded, isTarget = false, editor, className, ...props
}: SideRowProps) {
  const content = (
    <>
      <Icon size={15} className="shrink-0" aria-hidden />
      <span className="truncate" title={label}>
        {label}
      </span>
      {hint !== undefined && <span className="ml-auto max-w-1/2 shrink-0 truncate pl-1 text-xs text-muted">{hint}</span>}
    </>
  )
  return (
    <li
      {...props}
      onContextMenu={openRowMenu}
      className={cx(
        'group/row relative flex min-w-0 items-center rounded-md hover:bg-sunken has-data-popup-open:bg-sunken',
        isCurrent && 'bg-accent-soft',
        isTarget && 'bg-accent-soft outline-1 outline-accent',
        className,
      )}
    >
      {before}
      {editor ??
        (href === undefined ? (
          <button type="button" onClick={onPress} {...(isExpanded !== undefined && { 'aria-expanded': isExpanded })} className={LOOK}>
            {content}
          </button>
        ) : (
          <SideLink href={href} isCurrent={isCurrent} className={LOOK}>
            {content}
          </SideLink>
        ))}
      {!editor && (extra !== undefined || menu !== undefined) && (
        // They take no room until they are needed, so that names have all of it. On touch screens they are always there.
        <span className="flex w-0 shrink-0 items-center overflow-hidden pr-0 group-focus-within/row:w-auto group-focus-within/row:pr-1 group-hover/row:w-auto group-hover/row:pr-1 has-data-popup-open:w-auto has-data-popup-open:pr-1 pointer-coarse:w-auto pointer-coarse:pr-1">
          {extra}
          {menu !== undefined && (
            <Menu
              align="start"
              trigger={
                <button type="button" data-row-menu aria-label={`Menu of ${label}`} className={SMALL_BUTTON}>
                  <Ellipsis size={14} aria-hidden />
                </button>
              }
            >
              <MenuItems items={menu} />
            </Menu>
          )}
        </span>
      )}
    </li>
  )
}

export const SMALL_BUTTON =
  'flex size-5.5 shrink-0 items-center justify-center rounded-sm text-muted hover:bg-raised hover:text-text data-popup-open:text-text pointer-coarse:size-9'
