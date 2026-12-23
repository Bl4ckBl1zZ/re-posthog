import type { MockFeature } from './mock'
import { shared } from './shared'

/** The `mock.ts` of every feature folder. Playwright finds them by itself, in `e2e/fixtures.ts`. The endpoints of a feature win over the shared ones. */
const found = import.meta.glob<{ mock: MockFeature }>('../features/*/mock.ts', { eager: true })

export const mockFeatures = [...Object.values(found).map(({ mock }) => mock), ...shared]
