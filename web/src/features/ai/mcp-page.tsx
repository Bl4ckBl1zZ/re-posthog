import { Link } from '@tanstack/react-router'

import { useCurrentProject } from '@/app/session'
import { LinkButton } from '@/components/button'
import { CodeBlock, CopyField } from '@/components/code-block'
import { PageHeader, Panel } from '@/components/page'

const TOOLS: [string, string][] = [
  ['Queries', 'query'],
  ['Insights', 'insight'],
  ['Dashboards', 'dashboard'],
  ['Feature flags', 'feature_flag'],
  ['Events and properties', 'event_definition, property_definition'],
  ['Errors', 'error_tracking'],
  ['Persons', 'person'],
  ['AI traces and costs', 'query'],
  ['Prompts', 'llm_prompt'],
  ['List of projects', 'project'],
]

export function McpPage() {
  const { team } = useCurrentProject()
  const address = `${window.location.origin}/mcp`
  const config = JSON.stringify(
    { mcpServers: { analytics: { type: 'http', url: address, headers: { Authorization: 'Bearer <your key>' } } } },
    null,
    2,
  )
  return (
    <>
      <PageHeader
        title="Connect an assistant"
        back={
          <Link to="/project/$teamId/ai" params={{ teamId: team.id }} className="hover:underline">
            AI observability
          </Link>
        }
        description="With the Model Context Protocol, assistants such as Claude or Cursor can ask questions about your data and change what you let them."
      />
      <div className="flex max-w-3xl flex-col gap-4">
        <Panel
          title="1. Make a key"
          actions={<LinkButton to="/project/$teamId/settings/api-keys" params={{ teamId: team.id }}>API keys</LinkButton>}
        >
          The assistant can do what its personal API key can, and nothing else. Give it only what it needs, for example read access.
        </Panel>
        <Panel title="2. Add the server">
          <div className="flex flex-col gap-3">
            <CopyField value={address} label="address" />
            <CodeBlock code={`claude mcp add --transport http analytics ${address} --header "Authorization: Bearer <your key>"`} label="Claude Code" />
            <CodeBlock code={config} label="Configuration file" />
            <p className="text-muted">
              If the key sees several projects, tell the assistant the number of this one: {team.id}.
            </p>
          </div>
        </Panel>
        <Panel title="What it can use" description="With the scope that the key needs. Write access is only used to create or change something.">
          <dl className="grid grid-cols-[minmax(8rem,auto)_1fr] gap-x-6 gap-y-1">
            {TOOLS.map(([label, scope]) => (
              <div key={label} className="contents">
                <dt>{label}</dt>
                <dd className="font-mono text-xs leading-5 text-muted">{scope}</dd>
              </div>
            ))}
          </dl>
        </Panel>
      </div>
    </>
  )
}
