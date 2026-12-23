import type { MockFeature } from './mock'
import { taxonomy } from './taxonomy'

/** The `mock.ts` of every feature folder. Playwright finds them by itself, in `e2e/fixtures.ts`. */
const found = import.meta.glob<{ mock: MockFeature }>('../features/*/mock.ts', { eager: true })

export const mockFeatures = [...Object.values(found).map(({ mock }) => mock), taxonomy]
