/** All results of widgets, so that a dashboard can ask for them again. */
export const widgetsKey = (teamId: number) => ['widgets', teamId] as const
