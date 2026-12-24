import { Palette } from '@/app/command-palette'
import { useCurrentProject } from '@/app/session'

/** The search of Ctrl+K as a page of its own. */
export function SearchPage() {
  const { project } = useCurrentProject()
  return (
    <div className="mx-auto flex max-w-2xl flex-col gap-4 pt-[8vh]">
      <title>Search · Analytics</title>
      <h1 className="text-center text-xl font-semibold tracking-tight wrap-anywhere">Search in {project.name}</h1>
      <div className="overflow-hidden rounded-lg border border-line bg-raised shadow-popup">
        <Palette />
      </div>
    </div>
  )
}
