import { Panel } from './page'
import { type IconKind, ValueIcon, WithIcon } from './value-icon'

const VALUES: Record<IconKind, readonly string[]> = {
  country: ['FI', 'DE', 'JP', 'US', 'PL', 'NP', 'XX'],
  browser: ['Chrome', 'Safari', 'Firefox', 'Microsoft Edge', 'Opera', 'Samsung Internet', 'Brave', 'Vivaldi', 'DuckDuckGo', 'Unknown one'],
  system: ['Windows', 'Mac OS X', 'iOS', 'Android', 'Linux', 'Ubuntu', 'Chrome OS', 'PlayStation'],
  device: ['Desktop', 'Mobile', 'Tablet', 'TV', 'Console', 'Wearable'],
  app: ['Facebook', 'Instagram', 'TikTok', 'LinkedIn', 'Slack'],
}

export default function Example() {
  return (
    <Panel title="Flags and logos">
      <div className="flex flex-col gap-3">
        {(Object.keys(VALUES) as IconKind[]).map((kind) => (
          <ul key={kind} aria-label={kind} className="flex flex-wrap gap-x-4 gap-y-1">
            {VALUES[kind].map((value) => (
              <li key={value}>
                <WithIcon kind={kind} value={value}>
                  {value}
                </WithIcon>
              </li>
            ))}
          </ul>
        ))}
        <p>
          Alone: <ValueIcon kind="country" value="FI" label="Finland" />
        </p>
      </div>
    </Panel>
  )
}
