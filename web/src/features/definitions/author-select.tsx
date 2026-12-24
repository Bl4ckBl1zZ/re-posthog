import { type Author, authorName } from './api'
import { ChoiceSelect } from './tag-select'

interface AuthorSelectProps {
  /** The things of the list. Whoever made one of them can be chosen. */
  rows: readonly { created_by: Author | null }[] | undefined
  /** Ids of people, as text. */
  value: readonly string[]
  onChange: (value: string[]) => void
}

/** Filters a list by who made its things. */
export function AuthorSelect({ rows, value, onChange }: AuthorSelectProps) {
  const people = new Map(rows?.flatMap(({ created_by: author }) => (author ? [[String(author.id), authorName(author)] as const] : [])))
  return (
    <ChoiceSelect
      name="Created by"
      any="Any user"
      many={(count) => `${count} users`}
      options={rows && [...people].map(([id, label]) => ({ value: id, label }))}
      value={value}
      onChange={onChange}
    />
  )
}

export const isBy = (authors: readonly string[], { created_by: author }: { created_by: Author | null }) =>
  authors.length === 0 || (author !== null && authors.includes(String(author.id)))
