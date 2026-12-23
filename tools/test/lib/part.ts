// PART=1/4 runs the first of four parts of a suite, each on a machine of its own.

const [index, count] = (process.env.PART || "1/1").split("/").map(Number);
if (!(index >= 1 && index <= count)) throw new Error(`PART is ${process.env.PART}, but must be like 1/4`);

export const part = { index, count };

/** What this part has to do, in the old order. Every part comes to the same shares, which take about
 * the same time: the longest goes first, always to the part that has least. */
export function share<Item>(items: Item[], seconds: (item: Item) => number): Item[] {
  const full = Array<number>(count).fill(0);
  const owner = new Map<number, number>();
  const longest = items.map((item, at) => ({ at, time: seconds(item) })).sort((a, b) => b.time - a.time || a.at - b.at);
  for (const { at, time } of longest) {
    const least = full.indexOf(Math.min(...full));
    full[least] += time;
    owner.set(at, least);
  }
  return items.filter((_, at) => owner.get(at) === index - 1);
}
