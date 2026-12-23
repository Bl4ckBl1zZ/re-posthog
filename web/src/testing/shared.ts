import type { MockFeature } from './mock'
import { queries } from './query'
import { taxonomy } from './taxonomy'

/** Endpoints that belong to no feature. */
export const shared: MockFeature[] = [taxonomy, queries]
