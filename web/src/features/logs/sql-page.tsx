import { Link } from '@tanstack/react-router'
import { Play } from 'lucide-react'
import { useState } from 'react'

import { useQueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { Button } from '@/components/button'
import { CodeEditor } from '@/components/code-editor'
import { Panel } from '@/components/page'
import { QueryView } from '@/components/query-view'
import { complete } from '@/features/sql/api'
import { SqlTable } from '@/features/sql/sql-table'

import { LogsScene } from './logs-scene'
import { isText, useStored } from './stored'

const START = `SELECT timestamp, severity_text, service_name, body
FROM logs
WHERE timestamp > now() - INTERVAL 1 HOUR
ORDER BY timestamp DESC
LIMIT 100`

const LOOK = {}

/** SQL over the logs, which this browser remembers. */
export function LogsSqlPage() {
  const { team } = useCurrentProject()
  const [sql, setSql] = useStored('sql', START, isText)
  const [asked, setAsked] = useState(sql)
  const run = useQueryRun<unknown[][]>(team.id, asked.trim() === '' ? null : { query: { kind: 'HogQLQuery', query: asked } })
  const start = () => (sql === asked ? run.refresh() : setAsked(sql))
  return (
    <LogsScene tab="sql">
      <div className="flex flex-col gap-3">
        <CodeEditor
          label="Query"
          language="sql"
          height="14rem"
          value={sql}
          onChange={setSql}
          onSubmit={start}
          complete={(context) => complete(team.id, [], context)}
        />
        <div className="flex items-center gap-3">
          <Button variant="primary" icon={<Play size={14} aria-hidden />} onClick={start}>
            Run
          </Button>
          <Link to="/project/$teamId/sql" params={{ teamId: team.id }} search={{ q: sql }} className="text-accent hover:underline">
            Open the SQL editor
          </Link>
        </div>
        <Panel flush>
          <QueryView run={run}>
            {({ columns, types, results }) => (
              <SqlTable
                data={{ columns: columns ?? [], types: (types ?? []).map(([, type]) => type), rows: results }}
                look={LOOK}
                title="Logs"
              />
            )}
          </QueryView>
        </Panel>
      </div>
    </LogsScene>
  )
}
