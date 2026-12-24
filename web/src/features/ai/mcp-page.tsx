import { Cable } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { AppLink } from '@/components/app-link'
import { BackLink } from '@/components/back-link'
import { LinkButton } from '@/components/button'
import { CodeBlock, CopyField } from '@/components/code-block'
import { Panel } from '@/components/page'
import { SceneHeader } from '@/components/scene'
import { Switch } from '@/components/switch'
import { Tabs } from '@/components/tabs'

/** What a personal API key needs for each part. */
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

const CLIENTS = ['claude', 'claude-code', 'cursor', 'codex', 'chatgpt'] as const
type Client = (typeof CLIENTS)[number]
const NAMES: Record<Client, string> = { claude: 'Claude', 'claude-code': 'Claude Code', cursor: 'Cursor', codex: 'Codex', chatgpt: 'ChatGPT' }

interface Choices {
  /** Number of the project, or null: that of the page where one signs in. */
  project: number | null
  readOnly: boolean
  allTools: boolean
}

/** The address of the server, with what somebody wants from it. */
export function mcpAddress(origin: string, { project, readOnly, allTools }: Choices): string {
  const query = [project !== null && `project_id=${project}`, readOnly && 'readonly=true', allTools && 'tools=all'].filter(Boolean).join('&')
  return `${origin}/mcp${query && `?${query}`}`
}

const json = (value: unknown) => JSON.stringify(value, null, 2)

function Steps({ children }: { children: ReactNode }) {
  return <ol className="flex list-decimal flex-col gap-3 pl-5">{children}</ol>
}

const FromOutside = () => (
  <p className="text-muted">It calls from the servers of its maker, so this address must be reachable from the internet with https.</p>
)

/** Addresses in commands have quotes: a shell reads `?` and `&` as signs of its own. */
function stepsFor(client: Client, address: string): ReactNode {
  switch (client) {
    case 'claude':
      return (
        <>
          <Steps>
            <li>On the web, the desktop or the phone, open Settings, Connectors.</li>
            <li>Add a custom connector and paste the address.</li>
            <li>Press Connect, and sign in on the page that opens.</li>
          </Steps>
          <FromOutside />
        </>
      )
    case 'claude-code':
      return (
        <>
          <Steps>
            <li>
              Add the server:
              <CodeBlock code={`claude mcp add --transport http analytics "${address}"`} label="Command for Claude Code" />
            </li>
            <li>
              Sign in with <code className="font-mono text-xs">/mcp</code> in a session, or with this command. Over SSH, add{' '}
              <code className="font-mono text-xs">--no-browser</code>.
              <CodeBlock code="claude mcp login analytics" label="Sign in with Claude Code" />
            </li>
          </Steps>
          <p className="text-muted">
            With <code className="font-mono text-xs">claude -p</code> nobody can sign in. Use an API key there.
          </p>
        </>
      )
    case 'cursor':
      return (
        <Steps>
          <li>
            Put this into <code className="font-mono text-xs">mcp.json</code>:
            <CodeBlock code={json({ mcpServers: { analytics: { url: address } } })} label="mcp.json for Cursor" />
          </li>
          <li>Open the MCP settings of Cursor and sign in from there.</li>
        </Steps>
      )
    case 'codex':
      return (
        <Steps>
          <li>
            Add the server:
            <CodeBlock code={`codex mcp add analytics --url "${address}"`} label="Command for Codex" />
          </li>
          <li>
            Sign in:
            <CodeBlock code="codex mcp login analytics" label="Sign in with Codex" />
          </li>
        </Steps>
      )
    case 'chatgpt':
      return (
        <>
          <Steps>
            <li>Turn on developer mode in the settings.</li>
            <li>Add a custom MCP server with the address, and choose OAuth.</li>
            <li>Sign in on the page that opens.</li>
          </Steps>
          <FromOutside />
        </>
      )
  }
}

export function McpPage() {
  const { team } = useCurrentProject()
  const [client, setClient] = useState<Client>('claude')
  const [onlyThis, setOnlyThis] = useState(false)
  const [readOnly, setReadOnly] = useState(false)
  const [allTools, setAllTools] = useState(false)
  const address = mcpAddress(window.location.origin, { project: onlyThis ? team.id : null, readOnly, allTools })
  const withKey = json({ mcpServers: { analytics: { type: 'http', url: address, headers: { Authorization: 'Bearer <your key>' } } } })
  return (
    <>
      <SceneHeader
        name="Connect an assistant"
        icon={<Cable size={18} aria-hidden />}
        description="With the Model Context Protocol, assistants such as Claude or Cursor can ask questions about your data and change what you let them."
        back={
          <BackLink to="/project/$teamId/ai" memoryKey="ai">
            AI observability
          </BackLink>
        }
      />
      <div className="flex max-w-3xl flex-col gap-4">
        <Panel title="Address" description="This is all that an assistant needs. It opens a page of this server, where you sign in and choose what it may do.">
          <div className="flex flex-col gap-4">
            <CopyField value={address} label="address" />
            <div role="group" aria-label="Choices in the address" className="flex flex-col gap-3">
              <Switch
                label="Start with this project"
                hint={`Project ${team.id}. It is used when the assistant names no other. This is not a limit: that is what you choose when you sign in.`}
                checked={onlyThis}
                onChange={setOnlyThis}
              />
              <Switch label="Read only" hint="Leaves out all tools that change something." checked={readOnly} onChange={setReadOnly} />
              <Switch
                label="All tools by name"
                hint="Without this it gets those that are used most, and one that finds and calls the others. Many assistants cannot take all of them."
                checked={allTools}
                onChange={setAllTools}
              />
            </div>
            <p className="text-muted">
              For some parts only, add for example <code className="font-mono text-xs">features=flags,surveys</code> to the address.
            </p>
          </div>
        </Panel>
        <Panel title="Add it to your assistant" description="Names of menus can be a little different in your version.">
          <Tabs
            label="Assistant"
            value={client}
            onChange={setClient}
            tabs={CLIENTS.map((value) => ({ value, label: NAMES[value], content: <div className="flex flex-col gap-3">{stepsFor(value, address)}</div> }))}
          />
        </Panel>
        <Panel title="What is connected">
          Assistants that you let in are listed under{' '}
          <AppLink href={`/project/${team.id}/settings/connected-apps`} className="font-medium text-accent hover:underline">
            Connected apps
          </AppLink>
          . You can end their access there at any time.
        </Panel>
        <Panel
          title="With an API key instead"
          description="For programs without a browser to sign in with."
          actions={
            <LinkButton to="/project/$teamId/settings/api-keys" params={{ teamId: team.id }}>
              API keys
            </LinkButton>
          }
        >
          <div className="flex flex-col gap-3">
            <p>Make a personal API key and send it with each request. The program can do what the key can, and nothing else, so give it only what it needs.</p>
            <CodeBlock code={withKey} label="Configuration file" />
            <CodeBlock code={`claude mcp add --transport http analytics "${address}" --header "Authorization: Bearer <your key>"`} label="Claude Code with a key" />
            <details>
              <summary className="cursor-pointer text-muted">Scopes that a key needs</summary>
              <p className="mt-2 text-muted">Write access is only used to create or change something. Other tools need the scope of their part.</p>
              <dl className="mt-2 grid grid-cols-[minmax(8rem,auto)_1fr] gap-x-6 gap-y-1">
                {TOOLS.map(([label, scope]) => (
                  <div key={label} className="contents">
                    <dt>{label}</dt>
                    <dd className="font-mono text-xs leading-5 text-muted">{scope}</dd>
                  </div>
                ))}
              </dl>
            </details>
          </div>
        </Panel>
      </div>
    </>
  )
}
