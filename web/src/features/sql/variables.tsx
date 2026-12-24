import { Menu as Base } from '@base-ui/react/menu'
import { ChevronRight, Code, Copy, Plus, Settings, Settings2, SquarePlus, Trash2, Variable as VariableIcon } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { Button, IconButton, LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { MenuItem } from '@/components/menu'
import { Popover } from '@/components/popover'
import { POPUP, POPUP_GROUP_LABEL } from '@/components/popup'
import { toast } from '@/components/toast'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'

import type { Variable } from './api'
import { type Draft, valueOf, variablesIn } from './node'
import { VariableDialog } from './variable-form'
import { VariableInput } from './variable-input'

interface VariablesMenuProps {
  teamId: number
  draft: Draft
  variables: readonly Variable[]
  onChange: (values: Draft['values']) => void
  onInsert: (text: string) => void
  /** Takes the variable out of the text. */
  onRemove: (code: string) => void
  onRun: () => void
}

const referenceTo = (code: string) => `{variables.${code}}`
const ROW = 'flex min-h-8 w-full min-w-0 items-center gap-2 rounded-sm px-2 py-1 text-left hover:bg-sunken pointer-coarse:min-h-10'

/** All variables of the project, and the values that this query runs with. */
export function VariablesMenu({ teamId, draft, variables, onChange, onInsert, onRemove, onRun }: VariablesMenuProps) {
  const [isOpen, setOpen] = useState(false)
  const [search, setSearch] = useState('')
  const [dialog, setDialog] = useState<{ variable?: Variable; type?: Variable['type'] } | null>(null)
  const used = variablesIn(draft.sql)
  const find = (code: string) => variables.find(({ code_name }) => code_name === code)
  const fits = (code: string) => `${find(code)?.name ?? ''} ${code}`.toLowerCase().includes(search.trim().toLowerCase())
  const unused = Object.keys(draft.values).filter((code) => !used.includes(code) && find(code))
  const others = variables.map(({ code_name }) => code_name).filter((code) => !used.includes(code) && !unused.includes(code))
  const insert = (code: string) => {
    setOpen(false)
    onInsert(referenceTo(code))
  }
  const edit = (next: NonNullable<typeof dialog>) => {
    setOpen(false)
    setDialog(next)
  }
  const withValue = (codes: string[], title: string) =>
    codes.some(fits) && (
      <Section title={title}>
        {codes.filter(fits).map((code) => (
          <Used
            key={code}
            code={code}
            variable={find(code)}
            value={valueOf(draft, code, find(code))}
            isUsed={used.includes(code)}
            onChange={(value) => onChange({ ...draft.values, [code]: value })}
            onInsert={() => insert(code)}
            onRemove={() => {
              const { [code]: _, ...rest } = draft.values
              if (used.includes(code)) onRemove(code)
              else onChange(rest)
            }}
            onEdit={(variable) => edit({ variable })}
            onRun={() => {
              setOpen(false)
              onRun()
            }}
          />
        ))}
      </Section>
    )
  return (
    <>
      <Popover
        label="Variables"
        open={isOpen}
        onOpenChange={setOpen}
        trigger={
          <Button size="sm" variant="ghost" icon={<VariableIcon size={14} aria-hidden />}>
            Variables
            {used.length > 0 && <Dot label={`${used.length} used in the query`} />}
          </Button>
        }
      >
        <div className="flex w-80 max-w-full flex-col p-1">
          <div className="p-1">
            <Input aria-label="Search variables" placeholder="Search variables" value={search} onValueChange={setSearch} />
          </div>
          <div className="max-h-80 overflow-y-auto">
            {withValue(used, 'Used in query')}
            {withValue(unused, 'Unused in query (values retained)')}
            {others.some(fits) && (
              <Section title={used.length + unused.length > 0 ? 'Other variables' : 'Variables'}>
                {others.filter(fits).map((code) => {
                  const variable = find(code)!
                  return (
                    <li key={code} className="flex items-center">
                      <button type="button" title="Insert into query" onClick={() => insert(code)} className={ROW}>
                        <Name variable={variable} code={code} />
                      </button>
                      <IconButton size="sm" label={`Modify ${variable.name}`} icon={<Settings2 size={14} aria-hidden />} onClick={() => edit({ variable })} />
                    </li>
                  )
                })}
              </Section>
            )}
            {![...used, ...unused, ...others].some(fits) && <p className="px-2 py-3 text-muted">{search.trim() === '' ? 'No variables yet' : 'No matching variables'}</p>}
          </div>
          <div className="-mx-1 mt-1 flex flex-col border-t border-line px-1 pt-1 [&>*]:w-full [&>*]:justify-start">
            <LinkButton to="/project/$teamId/data-management/variables" params={{ teamId }} variant="ghost" size="sm" icon={<Settings size={14} aria-hidden />}>
              Manage SQL variables
            </LinkButton>
            <NewVariable onPick={(type) => edit({ type })} />
          </div>
        </div>
      </Popover>
      {dialog && (
        <VariableDialog
          teamId={teamId}
          variable={dialog.variable}
          type={dialog.type}
          onClose={() => setDialog(null)}
          onSaved={({ code_name }) => {
            if (!dialog.variable) onInsert(referenceTo(code_name))
          }}
        />
      )}
    </>
  )
}

export function Dot({ label }: { label: string }) {
  return (
    <span className="size-1.5 rounded-full bg-danger">
      <span className="sr-only">{label}</span>
    </span>
  )
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section aria-label={title}>
      <h3 className={POPUP_GROUP_LABEL}>{title}</h3>
      <ul>{children}</ul>
    </section>
  )
}

function Name({ variable, code }: { variable: Variable | undefined; code: string }) {
  return (
    <>
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate font-medium">{variable?.name ?? code}</span>
        <span className="truncate font-mono text-xs text-muted">{referenceTo(code)}</span>
      </span>
      <span className="shrink-0 rounded-sm bg-sunken px-1 text-xs text-muted">{variable?.type ?? 'Unknown'}</span>
    </>
  )
}

interface UsedProps {
  code: string
  /** `undefined` for one that the project does not have. */
  variable: Variable | undefined
  value: unknown
  isUsed: boolean
  onChange: (value: unknown) => void
  onInsert: () => void
  onRemove: () => void
  onEdit: (variable: Variable) => void
  onRun: () => void
}

function Used({ code, variable, value, isUsed, onChange, onInsert, onRemove, onEdit, onRun }: UsedProps) {
  const [isOpen, setOpen] = useState(false)
  const name = variable?.name ?? code
  return (
    <li>
      <button type="button" aria-expanded={isOpen} onClick={() => setOpen(!isOpen)} className={ROW}>
        <Name variable={variable} code={code} />
        <ChevronRight size={14} aria-hidden className={cx('shrink-0 text-muted transition-transform', isOpen && 'rotate-90')} />
      </button>
      {isOpen && (
        <div className="mb-1 ml-2 flex flex-col border-l border-line pl-2">
          <form
            className="p-1"
            onSubmit={(event) => {
              event.preventDefault()
              onRun()
            }}
          >
            <VariableInput label={name} variable={variable} value={value} onChange={onChange} />
            {/* Enter runs the query, which needs a button in the form. */}
            <button type="submit" className="sr-only" tabIndex={-1} aria-hidden>
              Run
            </button>
          </form>
          <div className="flex flex-col [&>*]:w-full [&>*]:justify-start">
            <Button size="sm" variant="ghost" icon={<SquarePlus size={14} aria-hidden />} onClick={onInsert}>
              Insert into query
            </Button>
            <Button size="sm" variant="ghost" icon={<Trash2 size={14} aria-hidden />} onClick={onRemove}>
              {isUsed ? 'Remove from this query' : 'Forget this value'}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              icon={<Copy size={14} aria-hidden />}
              onClick={() =>
                void copyText(referenceTo(code)).then(
                  () => toast.success('Copied variable code'),
                  () => toast.error('Could not copy'),
                )
              }
            >
              Copy variable code
            </Button>
            {variable && (
              <Button size="sm" variant="ghost" icon={<Code size={14} aria-hidden />} onClick={() => onEdit(variable)}>
                Modify variable
              </Button>
            )}
          </div>
        </div>
      )}
    </li>
  )
}

const KINDS: Variable['type'][] = ['String', 'Number', 'Boolean', 'List', 'Date']

function NewVariable({ onPick }: { onPick: (type: Variable['type']) => void }) {
  return (
    <Base.Root>
      <Base.Trigger
        render={
          <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />}>
            New variable
          </Button>
        }
      />
      <Base.Portal>
        <Base.Positioner side="right" align="end" sideOffset={4} className="z-50">
          <Base.Popup className={cx(POPUP, 'min-w-32 p-1')}>
            {KINDS.map((type) => (
              <MenuItem key={type} onSelect={() => onPick(type)}>
                {type}
              </MenuItem>
            ))}
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  )
}
