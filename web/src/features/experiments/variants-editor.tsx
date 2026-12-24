import { Plus, Scale, Trash2 } from 'lucide-react'

import { Button, IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { Tooltip } from '@/components/tooltip'
import { Percentage } from '@/features/flags/conditions'
import { letterOf, Mark } from '@/features/flags/lettermark'

import type { Variant } from './api'

const MAX = 20

/** Equal shares that add up to exactly 100. */
export function split(variants: readonly Variant[]): Variant[] {
  const share = Math.floor(100 / variants.length)
  const rest = 100 - share * variants.length
  return variants.map((variant, index) => ({ ...variant, rollout_percentage: share + (index < rest ? 1 : 0) }))
}

/** Another share for one of them. Of two, the other one gets the rest. */
export function withShare(variants: readonly Variant[], index: number, share: number): Variant[] {
  const next = variants.map((variant, at) => (at === index ? { ...variant, rollout_percentage: share } : variant))
  const other = next[1 - index]
  if (variants.length === 2 && other && share >= 0 && share <= 100) next[1 - index] = { ...other, rollout_percentage: Number((100 - share).toFixed(2)) }
  return next
}

export function variantsProblem(variants: readonly Variant[]): string | null {
  const names = variants.map(({ key }) => key.trim())
  if (names.some((key) => !/^[\w-]+$/.test(key))) return 'Keys of variants can have letters, digits, - and _.'
  if (new Set(names).size < names.length) return 'Two variants have the same key.'
  if (variants.some(({ rollout_percentage: share }) => !(share >= 0 && share <= 100))) return 'A share is between 0 and 100%.'
  const total = variants.reduce((sum, { rollout_percentage: share }) => sum + share, 0)
  return Math.abs(total - 100) > 0.01 ? `Percentage splits must sum to 100 (currently ${Number(total.toFixed(2))}).` : null
}

interface DistributionEditorProps {
  variants: readonly Variant[]
  onChange: (variants: Variant[]) => void
  /** Share of all people who take part, in percent. */
  rollout: number
  onRollout: (rollout: number) => void
  /** Before the launch, variants can be added, renamed and removed. */
  canEditKeys?: boolean
}

/** Which part of the people gets which variant. */
export function DistributionEditor({ variants, onChange, rollout, onRollout, canEditKeys = false }: DistributionEditorProps) {
  const problem = variantsProblem(variants)
  const add = () => {
    const taken = variants.map(({ key }) => key)
    const free = Array.from({ length: MAX + 1 }, (_, number) => `test-${number + 1}`).find((key) => !taken.includes(key))
    onChange(split([...variants, { key: free ?? '', rollout_percentage: 0 }]))
  }
  return (
    <div className="flex flex-col gap-5">
      <div role="group" aria-label="Variants" className="flex min-w-0 flex-col gap-2">
        <div className="flex items-center justify-between gap-2">
          <span className="font-medium">Variants</span>
          <Button size="sm" variant="ghost" icon={<Scale size={14} aria-hidden />} onClick={() => onChange(split(variants))}>
            Distribute evenly
          </Button>
        </div>
        <div className="rounded-md border border-line">
          <div aria-hidden className="flex gap-3 border-b border-line px-3 py-1.5 text-xs font-medium text-muted">
            <span className="w-5" />
            <span className="flex-1">Variant key</span>
            <span className="w-24">Split</span>
            {canEditKeys && <span className="w-7" />}
          </div>
          <ul className="divide-y divide-line">
            {variants.map((variant, index) => (
              <li key={index} className="flex items-center gap-3 px-3 py-1.5">
                <Mark>{letterOf(index)}</Mark>
                <span className="min-w-0 flex-1">
                  {canEditKeys ? (
                    <Input
                      mono
                      aria-label={`Key of variant ${index + 1}`}
                      value={variant.key}
                      onValueChange={(key) => onChange(variants.map((one, at) => (at === index ? { ...one, key: key.replace(/\s/g, '-') } : one)))}
                    />
                  ) : (
                    <span className="font-mono text-xs wrap-anywhere">{variant.key}</span>
                  )}
                </span>
                <Percentage
                  aria-label={`Share of variant ${index + 1} in percent`}
                  value={variant.rollout_percentage}
                  onChange={(share) => onChange(withShare(variants, index, share))}
                />
                {canEditKeys && (
                  <IconButton
                    size="sm"
                    label={`Remove variant ${index + 1}`}
                    disabled={variants.length <= 2}
                    icon={<Trash2 size={14} aria-hidden />}
                    onClick={() => onChange(split(variants.filter((_, at) => at !== index)))}
                  />
                )}
              </li>
            ))}
          </ul>
        </div>
        {problem !== null && (
          <p role="alert" className="text-xs text-danger">
            {problem}
          </p>
        )}
        {canEditKeys && variants.length < MAX && (
          <div>
            <Button size="sm" icon={<Plus size={14} aria-hidden />} onClick={add}>
              Add variant
            </Button>
          </div>
        )}
      </div>
      <div className="flex flex-col gap-2">
        <div className="flex items-center justify-between gap-2">
          <Tooltip content="Share of all users who enter the experiment. The others are left out entirely and are not part of the analysis.">
            <span tabIndex={0} className="rounded-sm font-medium">
              Rollout percentage
            </span>
          </Tooltip>
          <Percentage aria-label="Rollout percentage" value={rollout} onChange={onRollout} />
        </div>
        <input
          type="range"
          min={0}
          max={100}
          step={1}
          aria-label="Rollout percentage as a slider"
          value={Number.isNaN(rollout) ? 0 : rollout}
          onChange={(event) => onRollout(Number(event.target.value))}
          className="w-full accent-accent"
        />
      </div>
      <TrafficPreview variants={variants} rollout={Number.isNaN(rollout) ? 0 : rollout} />
    </div>
  )
}

/** All people as one bar: a part for each variant, and what is left out of it. */
export function TrafficPreview({ variants, rollout }: { variants: readonly Variant[]; rollout: number }) {
  const total = variants.reduce((sum, { rollout_percentage: share }) => sum + (share || 0), 0)
  const inPercent = (value: number) => `${Number(value.toFixed(2))}%`
  const left = Math.max(0, 100 - rollout)
  return (
    <section aria-label="Traffic preview" className="flex flex-col gap-1.5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-xs font-medium">Traffic preview</span>
        {left > 0 && <span className="text-xs text-muted">Not released to {inPercent(left)}</span>}
      </div>
      <ul className="flex h-12 gap-px overflow-hidden rounded-md">
        {variants.map(({ key, rollout_percentage: share }, index) => (
          <li key={index} className="flex min-w-0" style={{ width: `${total === 0 ? 0 : ((share || 0) / total) * 100}%` }}>
            <span className="flex min-w-0 flex-col items-center justify-center overflow-hidden bg-accent-soft" style={{ width: `${rollout}%` }}>
              <span aria-hidden className="text-xs font-semibold">
                {letterOf(index)}
              </span>
              <span className="text-xs tabular-nums">
                <span className="sr-only">{key}: </span>
                {inPercent(((share || 0) * rollout) / 100)}
              </span>
            </span>
            <span aria-hidden className="flex-1 bg-sunken" />
          </li>
        ))}
      </ul>
    </section>
  )
}

/** The variants of a flag that is only used here. */
export function VariantsToRead({ variants, rollout }: { variants: readonly Variant[]; rollout: number }) {
  return (
    <div className="flex flex-col gap-5">
      <section className="flex flex-col gap-2">
        <p className="font-medium">Rollout</p>
        <p>
          Rollout percent <strong className="tabular-nums">{rollout}%</strong>
        </p>
        <TrafficPreview variants={variants} rollout={rollout} />
      </section>
      <section className="flex flex-col gap-2">
        <p className="font-medium">Variants</p>
        <ul aria-label="Variants" className="divide-y divide-line rounded-md border border-line">
          {variants.map(({ key, rollout_percentage: share }, index) => (
            <li key={key} className="flex items-center gap-3 px-3 py-1.5">
              <Mark>{letterOf(index)}</Mark>
              <span className="min-w-0 flex-1 font-mono text-xs wrap-anywhere">{key}</span>
              <span className="tabular-nums">{share}%</span>
            </li>
          ))}
        </ul>
      </section>
    </div>
  )
}
