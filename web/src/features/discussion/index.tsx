import { Comments } from './comments'
import { ItemHistory } from './history'

/**
 * Both take PostHog's name of the kind of thing: `Insight`, `Dashboard`, `FeatureFlag`,
 * `Experiment`, `Cohort`, `Person`, `ErrorTrackingIssue`, `Survey`, `Replay`. They fill the place
 * that they are put in, such as a side panel or a tab.
 */

/** Comments about one thing: write, answer, mention, react, and tasks to tick off. */
export function Discussion({ scope, itemId }: { scope: string; itemId: string }) {
  // Drafts and open threads belong to one thing.
  return <Comments key={`${scope} ${itemId}`} scope={scope} itemId={itemId} />
}

/** Who changed what, with the old and the new values. Without `itemId`, of all things of this kind. */
export function History({ scope, itemId }: { scope: string; itemId?: string }) {
  return <ItemHistory key={`${scope} ${itemId ?? ''}`} scope={scope} itemId={itemId} />
}
