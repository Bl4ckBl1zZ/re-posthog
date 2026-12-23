import { Plus, Trash2 } from 'lucide-react'

import { Button, IconButton } from '@/components/button'
import { Input } from '@/components/field'

import type { Variant } from './api'

const MAX = 20

/** Equal shares that add up to exactly 100. */
export function split(variants: readonly Variant[]): Variant[] {
  const share = Math.floor(100 / variants.length)
  const rest = 100 - share * variants.length
  return variants.map((variant, index) => ({ ...variant, rollout_percentage: share + (index < rest ? 1 : 0) }))
}

export function variantsProblem(variants: readonly Variant[]): string | null {
  const names = variants.map(({ key }) => key.trim())
  if (names.some((key) => !/^[\w-]+$/.test(key))) return 'Keys of variants can have letters, digits, - and _.'
  if (new Set(names).size < names.length) return 'Two variants have the same key.'
  const total = variants.reduce((sum, { rollout_percentage: share }) => sum + share, 0)
  return Math.abs(total - 100) > 0.01 ? `The shares must add up to 100%, not ${total}%.` : null
}

export function VariantsEditor({ variants, onChange }: { variants: readonly Variant[]; onChange: (variants: Variant[]) => void }) {
  const change = (index: number, next: Partial<Variant>) => {
    onChange(variants.map((variant, at) => (at === index ? { ...variant, ...next } : variant)))
  }
  return (
    <fieldset className="flex min-w-0 flex-col gap-2">
      <legend className="mb-1 font-medium">Variants</legend>
      <p className="text-xs text-muted">The others are compared with <code>control</code>, or with the first one.</p>
      <ul className="flex flex-col gap-2">
        {variants.map((variant, index) => (
          <li key={index} className="flex items-center gap-2">
            <Input mono aria-label={`Key of variant ${index + 1}`} value={variant.key} onValueChange={(key) => change(index, { key })} />
            <div className="w-24 shrink-0">
              <Input
                type="number"
                min={0}
                max={100}
                step="any"
                aria-label={`Share of variant ${index + 1} in percent`}
                value={String(variant.rollout_percentage)}
                onValueChange={(text) => change(index, { rollout_percentage: Number(text) })}
              />
            </div>
            <span aria-hidden>%</span>
            <IconButton
              label={`Remove variant ${index + 1}`}
              disabled={variants.length <= 2}
              icon={<Trash2 size={14} aria-hidden />}
              onClick={() => onChange(split(variants.filter((_, at) => at !== index)))}
            />
          </li>
        ))}
      </ul>
      {variants.length < MAX && (
        <div>
          <Button
            size="sm"
            variant="ghost"
            icon={<Plus size={14} aria-hidden />}
            onClick={() => {
              const taken = variants.map(({ key }) => key)
              const free = Array.from({ length: MAX + 1 }, (_, number) => `test-${number + 1}`).find((key) => !taken.includes(key))
              onChange(split([...variants, { key: free ?? '', rollout_percentage: 0 }]))
            }}
          >
            Add variant
          </Button>
        </div>
      )}
    </fieldset>
  )
}
