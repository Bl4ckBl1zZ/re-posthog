import { ChevronDown, X } from 'lucide-react'

import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { TaxonomicPicker } from '@/components/taxonomic-picker'
import { propertyLabel } from '@/lib/labels'

/** Events of the libraries, whose main property is known. Nobody can choose another one. */
const BUILT_IN = new Map([
  ['$pageview', '$pathname'],
  ['$pageleave', '$pathname'],
  ['$screen', '$screen_name'],
  ['$feature_flag_called', '$feature_flag'],
  ['$experiment_exposure', '$feature_flag'],
  ['$exception', '$exception_types'],
  ['$ai_generation', '$ai_model'],
  ['$ai_evaluation', '$ai_evaluation_name'],
  ['$ai_metric', '$ai_metric_name'],
  ['$ai_trace', '$ai_span_name'],
  ['$ai_span', '$ai_span_name'],
  ['$csp_violation', '$csp_violated_directive'],
  ['Deep link opened', 'url'],
  ['$mcp_tool_call', '$mcp_tool_name'],
  ['$mcp_resource_read', '$mcp_resource_name'],
  ['$mcp_prompt_get', '$mcp_resource_name'],
])

export const builtInPrimary = (event: string): string | null => BUILT_IN.get(event) ?? null

interface PrimaryPropertyFieldProps {
  event: string
  value: string | null
  onChange: (value: string | null) => void
}

/** Chooses the property that best sums up an event. */
export function PrimaryPropertyField({ event, value, onChange }: PrimaryPropertyFieldProps) {
  const builtIn = builtInPrimary(event)
  return (
    <div className="flex flex-col gap-1.5">
      <span className="font-medium">Primary property</span>
      {builtIn === null ? (
        <span className="flex items-center gap-1">
          <TaxonomicPicker
            groups={['event_properties']}
            eventNames={[event]}
            placeholder="Search properties"
            trigger={
              <Button aria-label={`Primary property: ${value === null ? 'none' : propertyLabel(value)}`}>
                <span className="max-w-64 truncate">{value === null ? 'Select a primary property' : propertyLabel(value)}</span>
                <ChevronDown size={14} className="text-muted" aria-hidden />
              </Button>
            }
            onPick={({ name }) => onChange(name)}
          />
          {value !== null && <IconButton label="Clear primary property" icon={<X size={14} aria-hidden />} onClick={() => onChange(null)} />}
        </span>
      ) : (
        <span className="flex items-center gap-1.5">
          {propertyLabel(builtIn)}
          <Badge>Built-in</Badge>
        </span>
      )}
      <p className="text-xs text-muted">
        {builtIn === null ? 'The one property that best sums up an event of this name.' : 'This event has a built-in primary property, which cannot be changed.'}
      </p>
    </div>
  )
}
