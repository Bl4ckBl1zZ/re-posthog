import { Link } from '@tanstack/react-router'

/** A person by one of their ids. */
export function PersonLink({ teamId, distinctId }: { teamId: number; distinctId: string }) {
  return (
    <>
      <span className="min-w-0 flex-1">{distinctId}</span>
      <Link to="/project/$teamId/persons" params={{ teamId }} className="text-accent hover:underline">
        Persons
      </Link>
    </>
  )
}
