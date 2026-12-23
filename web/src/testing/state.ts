import type { World } from './world'

/**
 * Data of one feature in the fake server, which its tests can look at and change. Each world has
 * its own, made on first use:
 *
 *     export const annotations = mockState(() => ({ items: [first] }))
 *     annotations(world).items.push(second)
 */
export function mockState<T extends object>(create: (world: World) => T): (world: World) => T {
  const states = new WeakMap<World, T>()
  return (world) => {
    let state = states.get(world)
    if (!state) states.set(world, (state = create(world)))
    return state
  }
}
