import { Link } from '@tanstack/react-router'

/** A person by one of their ids. */
export function PersonLink({ teamId, distinctId }: { teamId: number; distinctId: string }) {
  return (
    <Link to="/project/$teamId/person/$distinctId" params={{ teamId, distinctId }} className="text-accent hover:underline">
      {distinctId}
    </Link>
  )
}
