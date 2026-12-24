import { ArrowDown, ArrowUp, Plus, Trash2, X } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Combobox, MultiCombobox } from '@/components/combobox'
import { Select } from '@/components/select'
import { plainText } from '@/lib/plain-text'

import { SettingForm } from './environment-page'

interface Condition {
  id: string
  key: string
  op: string
  value?: string | string[]
}

export interface ChannelRule {
  id: string
  channel_type: string
  combiner: 'AND' | 'OR'
  items: Condition[]
}

const KEYS = [
  { value: 'utm_source', label: 'UTM Source' },
  { value: 'utm_medium', label: 'UTM Medium' },
  { value: 'utm_campaign', label: 'UTM Campaign' },
  { value: 'referring_domain', label: 'Referring Domain' },
  { value: 'url', label: 'URL' },
  { value: 'pathname', label: 'Pathname' },
  { value: 'hostname', label: 'Hostname' },
]
const OPERATORS = [
  { value: 'exact', label: 'is' },
  { value: 'is_not', label: 'is not' },
  { value: 'is_set', label: 'is set' },
  { value: 'is_not_set', label: 'is not set' },
  { value: 'icontains', label: 'contains' },
  { value: 'not_icontains', label: 'does not contain' },
  { value: 'regex', label: 'matches regex' },
  { value: 'not_regex', label: 'does not match regex' },
]
const needsValue = (op: string) => op !== 'is_set' && op !== 'is_not_set'

/** Those that visits get without rules. */
const USUAL = [
  'Direct',
  'Organic Search',
  'Organic Social',
  'Organic Video',
  'Organic Shopping',
  'Paid Search',
  'Paid Social',
  'Paid Video',
  'Paid Shopping',
  'Paid Unknown',
  'Cross Network',
  'Email',
  'SMS',
  'Push',
  'Audio',
  'Affiliate',
  'Referral',
  'Unknown',
]

const newCondition = (): Condition => ({ id: crypto.randomUUID(), key: 'utm_source', op: 'exact', value: [] })
const valuesOf = ({ value }: Condition): string[] => (Array.isArray(value) ? value.map(String) : value === undefined || value === '' ? [] : [String(value)])

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null

/** The rules of the setting. Rules from the API can lack ids. */
export function rulesIn(modifiers: unknown): ChannelRule[] {
  const saved = isObject(modifiers) ? modifiers.customChannelTypeRules : undefined
  if (!Array.isArray(saved)) return []
  return saved.filter(isObject).map((rule, index) => ({
    id: typeof rule.id === 'string' ? rule.id : `rule ${index}`,
    channel_type: plainText(rule.channel_type),
    combiner: rule.combiner === 'OR' ? 'OR' : 'AND',
    items: (Array.isArray(rule.items) ? rule.items.filter(isObject) : []).map((item, place) => ({
      id: typeof item.id === 'string' ? item.id : `condition ${index} ${place}`,
      key: plainText(item.key ?? 'utm_source'),
      op: plainText(item.op ?? 'exact'),
      ...(item.value !== undefined && item.value !== null && { value: item.value as string | string[] }),
    })),
  }))
}

/** What keeps the rules from being saved. */
export function problemOf(rules: readonly ChannelRule[]): string | undefined {
  if (rules.some(({ channel_type }) => channel_type.trim() === '')) return 'Choose a channel type for each rule'
  if (rules.some(({ items }) => items.length === 0)) return 'Each rule needs a condition'
  if (rules.some(({ items }) => items.some((item) => needsValue(item.op) && valuesOf(item).length === 0))) return 'Give each condition a value'
  return undefined
}

/** Such as "utm_source is newsletter: Email". The first rule that fits counts. */
export function ChannelTypes({ modifiers, disabled }: { modifiers: unknown; disabled: boolean }) {
  return (
    <div className="[&>div]:max-w-3xl">
      <SettingForm
        saved={{ rules: rulesIn(modifiers) }}
        problem={({ rules }) => problemOf(rules)}
        toChange={({ rules = [] }) => ({
          // Other queries have their own settings in there.
          settings: { modifiers: { ...(isObject(modifiers) ? modifiers : {}), customChannelTypeRules: rules } },
        })}
      >
        {({ rules }, edit) => (
          <>
            <ol aria-label="Channel type rules" className="flex flex-col gap-3">
              {rules.map((rule, index) => (
                <Rule
                  key={rule.id}
                  rule={rule}
                  number={index + 1}
                  known={[...new Set([...USUAL, ...rules.map(({ channel_type }) => channel_type).filter(Boolean)])]}
                  disabled={disabled}
                  onChange={(next) => edit({ rules: rules.with(index, next) })}
                  onRemove={() => edit({ rules: rules.toSpliced(index, 1) })}
                  {...(index > 0 && { onUp: () => edit({ rules: rules.toSpliced(index, 1).toSpliced(index - 1, 0, rule) }) })}
                  {...(index < rules.length - 1 && { onDown: () => edit({ rules: rules.toSpliced(index, 1).toSpliced(index + 1, 0, rule) }) })}
                />
              ))}
            </ol>
            {rules.length === 0 && disabled && <p className="text-muted">There are no rules.</p>}
            {!disabled && (
              <div>
                <Button
                  icon={<Plus size={14} aria-hidden />}
                  onClick={() => edit({ rules: [...rules, { id: crypto.randomUUID(), channel_type: '', combiner: 'AND', items: [newCondition()] }] })}
                >
                  Add rule
                </Button>
              </div>
            )}
          </>
        )}
      </SettingForm>
    </div>
  )
}

interface RuleProps {
  rule: ChannelRule
  number: number
  known: string[]
  disabled: boolean
  onChange: (rule: ChannelRule) => void
  onRemove: () => void
  onUp?: () => void
  onDown?: () => void
}

function Rule({ rule, number, known, disabled, onChange, onRemove, onUp, onDown }: RuleProps) {
  const change = (index: number, next: Partial<Condition>) => {
    const item = rule.items[index]
    if (item) onChange({ ...rule, items: rule.items.with(index, { ...item, ...next }) })
  }
  return (
    <li className="flex flex-col gap-3 rounded-md border border-line bg-surface p-3">
      <div className="flex flex-wrap items-center gap-2">
        <span>Set channel type to</span>
        <ChannelPicker value={rule.channel_type} known={known} number={number} disabled={disabled} onChange={(channel_type) => onChange({ ...rule, channel_type })} />
        <span className="flex-1" />
        {!disabled && (
          <>
            <IconButton size="sm" label={`Move rule ${number} up`} icon={<ArrowUp size={14} aria-hidden />} disabled={!onUp} onClick={onUp} />
            <IconButton size="sm" label={`Move rule ${number} down`} icon={<ArrowDown size={14} aria-hidden />} disabled={!onDown} onClick={onDown} />
            <IconButton size="sm" label={`Remove rule ${number}`} icon={<Trash2 size={14} aria-hidden />} onClick={onRemove} />
          </>
        )}
      </div>
      {rule.items.length > 1 && (
        <div className="flex items-center gap-2">
          <span>When</span>
          <Select
            aria-label={`Conditions of rule ${number}`}
            inline
            options={[
              { value: 'AND', label: 'All' },
              { value: 'OR', label: 'Any' },
            ]}
            value={rule.combiner}
            onChange={(combiner) => onChange({ ...rule, combiner })}
            disabled={disabled}
          />
          <span>conditions are met</span>
        </div>
      )}
      <ul className="flex flex-col gap-2">
        {rule.items.map((item, index) => {
          const name = `condition ${index + 1} of rule ${number}`
          return (
            <li key={item.id} className="flex flex-wrap items-start gap-2 sm:flex-nowrap">
              <Select aria-label={`Property of ${name}`} inline options={KEYS} value={item.key} onChange={(key) => change(index, { key })} disabled={disabled} />
              <Select aria-label={`Operator of ${name}`} inline options={OPERATORS} value={item.op} onChange={(op) => change(index, { op })} disabled={disabled} />
              <div className="min-w-40 flex-1">
                {needsValue(item.op) && (
                  <MultiCombobox
                    aria-label={`Value of ${name}`}
                    placeholder="Enter a value"
                    allowCustom
                    options={[]}
                    values={valuesOf(item)}
                    onChange={(value) => change(index, { value })}
                    disabled={disabled}
                  />
                )}
              </div>
              {!disabled && rule.items.length > 1 && (
                <IconButton label={`Remove ${name}`} icon={<X size={14} aria-hidden />} onClick={() => onChange({ ...rule, items: rule.items.toSpliced(index, 1) })} />
              )}
            </li>
          )
        })}
      </ul>
      {!disabled && (
        <div>
          <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => onChange({ ...rule, items: [...rule.items, newCondition()] })}>
            Add condition
          </Button>
        </div>
      )}
    </li>
  )
}

/** One of the usual channels, or a new name. */
function ChannelPicker({ value, known, number, disabled, onChange }: { value: string; known: string[]; number: number; disabled: boolean; onChange: (value: string) => void }) {
  const [search, setSearch] = useState('')
  const text = search.trim()
  const isNew = text !== '' && !known.some((one) => one.toLowerCase() === text.toLowerCase())
  return (
    <Combobox
      aria-label={`Channel type of rule ${number}`}
      inline
      placeholder="Choose a channel type"
      searchPlaceholder="Search, or type a new one"
      options={[...known.map((one) => ({ value: one, label: one })), ...(isNew ? [{ value: text, label: text, description: 'New channel type' }] : [])]}
      value={value === '' ? null : value}
      onSearch={setSearch}
      onChange={onChange}
      disabled={disabled}
    />
  )
}
