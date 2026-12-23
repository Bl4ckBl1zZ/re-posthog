import { ArrowUp, Plus, X } from 'lucide-react'
import { useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Input, TextField } from '@/components/field'
import { describeFilter, isComplete, PropertyFilterEditor } from '@/components/property-filter'
import { Switch } from '@/components/switch'

import type { PathCleaning } from './api'
import { EnvironmentForm, EnvironmentPage } from './environment-form'

export function FiltersPage() {
  const { team } = useCurrentProject()
  return (
    <EnvironmentPage title="Filters" description="Rules that charts and lists of this project can use.">
      {(settings, disabled) => (
        <EnvironmentForm
          title="Your own people, and addresses"
          wide
          disabled={disabled}
          saved={{
            test_account_filters: settings.test_account_filters,
            path_cleaning_filters: settings.path_cleaning_filters,
            usual: settings.settings.test_account_filters_default_checked === true,
          }}
          toChange={({ path_cleaning_filters: rules, usual, ...rest }) => ({
            ...rest,
            ...(usual !== undefined && { settings: { test_account_filters_default_checked: usual } }),
            ...(rules && { path_cleaning_filters: rules.map((rule, order) => ({ ...rule, order })) }),
          })}
          problem={(values) => {
            if (!values.test_account_filters.every(isComplete)) return 'Finish or remove the empty filters first.'
            if (values.path_cleaning_filters.some(({ regex }) => regex === '')) return 'Each rule needs a pattern.'
            return undefined
          }}
        >
          {(values, edit) => (
            <>
              <section aria-label="Internal and test users" className="flex flex-col gap-2">
                <h3 className="font-medium">Internal and test users</h3>
                <p className="text-muted">
                  Charts that leave out internal users only count events that match all of these. For example: the e-mail
                  address does not contain your own domain.
                </p>
                {disabled ? (
                  <ul className="list-inside list-disc">
                    {values.test_account_filters.map((filter, index) => (
                      <li key={index}>{describeFilter(filter)}</li>
                    ))}
                  </ul>
                ) : (
                  <PropertyFilterEditor
                    teamId={team.id}
                    filters={values.test_account_filters}
                    onChange={(test_account_filters) => edit({ test_account_filters })}
                  />
                )}
                <Switch
                  label="Leave them out of new insights and lists"
                  checked={values.usual}
                  onChange={(usual) => edit({ usual })}
                  disabled={disabled}
                />
              </section>
              <PathRules
                rules={values.path_cleaning_filters}
                onChange={(path_cleaning_filters) => edit({ path_cleaning_filters })}
                disabled={disabled}
              />
            </>
          )}
        </EnvironmentForm>
      )}
    </EnvironmentPage>
  )
}

/** The path as charts will show it. Null for a pattern that only the server understands. */
export function cleanPath(path: string, rules: readonly PathCleaning[]): string | null {
  try {
    return rules.reduce((text, { regex, alias = '' }) => text.replace(new RegExp(regex, 'g'), () => alias), path)
  } catch {
    return null
  }
}

interface PathRulesProps {
  rules: readonly PathCleaning[]
  onChange: (rules: PathCleaning[]) => void
  disabled: boolean
}

function PathRules({ rules, onChange, disabled }: PathRulesProps) {
  const [example, setExample] = useState('')
  const set = (index: number, change: Partial<PathCleaning>) =>
    onChange(rules.map((rule, at) => (at === index ? { ...rule, ...change } : rule)))
  const moveUp = (index: number) => {
    const rule = rules[index]
    if (rule) onChange(rules.toSpliced(index, 1).toSpliced(index - 1, 0, rule))
  }
  return (
    <section aria-label="Path cleaning" className="flex flex-col gap-2">
      <h3 className="font-medium">Path cleaning</h3>
      <p className="text-muted">
        Shows pages that only differ in an id as one. Rules run from top to bottom. For example, <code>/user/\d+</code>{' '}
        becomes <code>/user/:id</code>.
      </p>
      <ol className="flex flex-col gap-2">
        {rules.map((rule, index) => (
          <li key={index} className="flex items-center gap-1.5">
            <Input
              mono
              aria-label={`Pattern ${index + 1}`}
              placeholder="Regular expression"
              value={rule.regex}
              onValueChange={(regex) => set(index, { regex })}
              disabled={disabled}
            />
            <Input
              mono
              aria-label={`Replacement ${index + 1}`}
              placeholder="Replacement"
              value={rule.alias ?? ''}
              onValueChange={(alias) => set(index, { alias })}
              disabled={disabled}
            />
            {!disabled && (
              <>
                <IconButton
                  label={`Move rule ${index + 1} up`}
                  icon={<ArrowUp size={14} aria-hidden />}
                  onClick={() => moveUp(index)}
                  disabled={index === 0}
                />
                <IconButton
                  label={`Remove rule ${index + 1}`}
                  icon={<X size={14} aria-hidden />}
                  onClick={() => onChange(rules.toSpliced(index, 1))}
                />
              </>
            )}
          </li>
        ))}
      </ol>
      {!disabled && (
        <div>
          <Button
            size="sm"
            variant="ghost"
            icon={<Plus size={14} aria-hidden />}
            onClick={() => onChange([...rules, { regex: '', alias: '' }])}
          >
            Add rule
          </Button>
        </div>
      )}
      {rules.length > 0 && (
        <TextField
          mono
          label="Try a path"
          placeholder="/user/123/orders"
          value={example}
          onValueChange={setExample}
          hint={
            example === '' ? 'Not saved.' : <>Becomes {cleanPath(example, rules) ?? 'something the server has to say'}</>
          }
        />
      )}
    </section>
  )
}
