import { type Insight, type InsightChanges, updateInsight } from './api'

const AT_ONCE = 5

/** One request for each insight, some side by side. Goes on after a mistake, and gives the insights that were changed. */
export async function changeAll<Item extends Pick<Insight, 'short_id'>>(teamId: number, items: readonly Item[], changesOf: (item: Item) => InsightChanges): Promise<{ done: Item[]; failed: number }> {
  const done: Item[] = []
  for (let from = 0; from < items.length; from += AT_ONCE) {
    const part = items.slice(from, from + AT_ONCE)
    const answers = await Promise.allSettled(part.map((item) => updateInsight(teamId, item.short_id, changesOf(item))))
    done.push(...part.filter((_, index) => answers[index]?.status === 'fulfilled'))
  }
  return { done, failed: items.length - done.length }
}

/** The tags of one insight after some were added or taken away. */
export const withTags = (tags: readonly string[], add: readonly string[], remove: readonly string[]): string[] => [
  ...tags.filter((tag) => !remove.includes(tag)),
  ...add.filter((tag) => !tags.includes(tag) && !remove.includes(tag)),
]
