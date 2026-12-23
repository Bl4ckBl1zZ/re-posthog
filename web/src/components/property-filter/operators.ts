export type PropertyKind = 'String' | 'Numeric' | 'Boolean' | 'DateTime' | 'Duration'

/** What the value of a filter looks like. */
export type ValueInput = 'none' | 'many' | 'text' | 'number' | 'range' | 'date' | 'cohort' | 'flag'

const operator = (label: string, input: ValueInput) => ({ label, input })

/** Every operator of PostHog's filters, by the name used in saved filters. */
export const OPERATORS = {
  exact: operator('is', 'many'),
  is_not: operator('is not', 'many'),
  icontains: operator('contains', 'text'),
  not_icontains: operator('does not contain', 'text'),
  icontains_multi: operator('contains any of', 'many'),
  not_icontains_multi: operator('contains none of', 'many'),
  starts_with: operator('starts with', 'text'),
  not_starts_with: operator('does not start with', 'text'),
  ends_with: operator('ends with', 'text'),
  not_ends_with: operator('does not end with', 'text'),
  regex: operator('matches regex', 'text'),
  not_regex: operator('does not match regex', 'text'),
  gt: operator('is greater than', 'number'),
  gte: operator('is at least', 'number'),
  lt: operator('is less than', 'number'),
  lte: operator('is at most', 'number'),
  min: operator('has minimum', 'number'),
  max: operator('has maximum', 'number'),
  between: operator('is between', 'range'),
  not_between: operator('is not between', 'range'),
  is_date_exact: operator('is on', 'date'),
  is_date_before: operator('is before', 'date'),
  is_date_after: operator('is after', 'date'),
  is_set: operator('is set', 'none'),
  is_not_set: operator('is not set', 'none'),
  is_cleaned_path_exact: operator('is path (cleaned)', 'text'),
  is_cleaned_path_not_exact: operator('is not path (cleaned)', 'text'),
  semver_eq: operator('is version', 'text'),
  semver_neq: operator('is not version', 'text'),
  semver_gt: operator('is version after', 'text'),
  semver_gte: operator('is version from', 'text'),
  semver_lt: operator('is version before', 'text'),
  semver_lte: operator('is version up to', 'text'),
  semver_tilde: operator('is version in ~ range', 'text'),
  semver_caret: operator('is version in ^ range', 'text'),
  semver_wildcard: operator('is version like 1.2.*', 'text'),
  in: operator('includes the person', 'cohort'),
  not_in: operator('does not include the person', 'cohort'),
  flag_evaluates_to: operator('evaluates to', 'flag'),
} as const satisfies Record<string, { label: string; input: ValueInput }>

export type PropertyOperator = keyof typeof OPERATORS

const SET = ['is_set', 'is_not_set'] as const
const CLEANED = ['is_cleaned_path_exact', 'is_cleaned_path_not_exact'] as const
const PATHS = ['$pathname', '$current_url']

const BY_KIND: Record<PropertyKind, readonly PropertyOperator[]> = {
  String: [
    ...(['exact', 'is_not', 'icontains', 'not_icontains', 'icontains_multi', 'not_icontains_multi'] as const),
    ...(['starts_with', 'not_starts_with', 'ends_with', 'not_ends_with', 'regex', 'not_regex'] as const),
    ...SET,
    ...(['semver_eq', 'semver_neq', 'semver_gt', 'semver_gte', 'semver_lt', 'semver_lte'] as const),
    ...(['semver_tilde', 'semver_caret', 'semver_wildcard'] as const),
  ],
  Numeric: [
    ...(['exact', 'is_not', 'gt', 'gte', 'lt', 'lte', 'between', 'not_between', 'min', 'max'] as const),
    ...(['regex', 'not_regex'] as const),
    ...SET,
  ],
  Boolean: ['exact', 'is_not', ...SET],
  DateTime: ['is_date_before', 'is_date_after', 'is_date_exact', ...SET],
  Duration: ['gt', 'lt'],
}

/** Kind is not known for a property that was never seen with a clear type. */
export function operatorsFor(kind: PropertyKind | null, key: string): readonly PropertyOperator[] {
  if (PATHS.includes(key)) return [...BY_KIND.String, ...CLEANED]
  if (kind) return BY_KIND[kind]
  return [...new Set([...BY_KIND.String, ...BY_KIND.Numeric, ...BY_KIND.DateTime])]
}
