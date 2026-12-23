import { CodeBlock } from '@/components/code-block'
import { Panel } from '@/components/page'
import { useCurrentProject } from '@/app/session'

import type { Product } from './api'

/** How to send the first logs or traces. */
export function Install({ product }: { product: Product }) {
  const { team } = useCurrentProject()
  const signal = product === 'logs' ? 'LOGS' : 'TRACES'
  const url = `${window.location.origin}/i/v1/${product}`
  const example = {
    resourceLogs: [{ scopeLogs: [{ logRecords: [{ severityText: 'info', body: { stringValue: 'Hello' } }] }] }],
  }
  return (
    <Panel
      title={product === 'logs' ? 'Send your first logs' : 'Send your first traces'}
      description="Any OpenTelemetry SDK or collector works, over HTTP with protobuf or JSON."
    >
      <div className="flex flex-col gap-4">
        <CodeBlock
          label="Environment variables"
          code={[
            `OTEL_EXPORTER_OTLP_${signal}_ENDPOINT=${url}`,
            `OTEL_EXPORTER_OTLP_${signal}_HEADERS="Authorization=Bearer ${team.api_token}"`,
            `OTEL_EXPORTER_OTLP_${signal}_PROTOCOL=http/protobuf`,
          ].join('\n')}
        />
        {product === 'logs' && (
          <CodeBlock
            label="Try it"
            code={`curl ${url} \\\n  -H "Authorization: Bearer ${team.api_token}" \\\n  -H "Content-Type: application/json" \\\n  -d '${JSON.stringify(example)}'`}
          />
        )}
        <p className="text-muted">
          Add the attributes <code>posthogDistinctId</code> and <code>sessionId</code> to find them by person and session.
        </p>
      </div>
    </Panel>
  )
}
