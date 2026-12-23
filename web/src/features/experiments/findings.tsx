import { Banner } from '@/components/banner'

import type { Finding } from './api'

/** What is wrong with an experiment, and what helps. */
export function Findings({ findings }: { findings: Finding[] }) {
  if (findings.length === 0) return null
  return (
    <div className="flex flex-col gap-2">
      {findings.map(({ code, title, detail, severity }) => (
        <Banner key={code} tone={severity === 'info' ? 'info' : 'warning'}>
          <strong className="font-medium">{title}</strong>
          <p>{detail}</p>
        </Banner>
      ))}
    </div>
  )
}
