// Flag inputs. A fixture's flags, cohorts, people and groups are written to the database of PostHog's own server, which
// then answers the request over HTTP. The situations follow PostHog's own tests (rust/feature-flags/src/flags/test_flag_matching.rs and the
// tests in properties/property_matching.rs); the oracle supplies every expectation.
import zlib from 'node:zlib'

const NOW = '2025-07-01T12:00:00Z'
/** JavaScript turns 5.0 into 5. */
const F = (text) => JSON.rawJSON(text)

// ---- hash: score = f(prefix + identifier + salt)
export const hashes = []
const hash = (name, description, prefix, identifier, salt = '') => hashes.push({ name, description, input: { prefix, identifier, salt } })
for (const id of ['some_distinct_id', 'test-identifier', 'example_id', 'example_id2']) hash(`posthog-${id.replaceAll('_', '-')}`, "Vector asserted in PostHog's test_calculate_hash", 'holdout-', id)
for (const id of ['user-1', 'user-2', 'user-3', '0197c5a0-0000-7000-8000-000000000001', 'ada@example.com']) {
    const slug = id.replace(/[^a-z0-9]+/g, '-')
    hash(`rollout-${slug}`, 'Rollout of flag "beta": prefix is the key and a dot', 'beta.', id)
    hash(`variant-${slug}`, 'Variant choice of flag "beta": salt is "variant"', 'beta.', id, 'variant')
}
hash('empty-identifier', 'The bare hash of an empty identifier. The matcher does not use it: see evaluate/distinct-id-empty-rollout-0', 'beta.', '')
hash('unicode-identifier', 'UTF-8 bytes are hashed', 'beta.', 'jürgen-🦔')
hash('case-sensitive', 'Case matters', 'beta.', 'USER-1')
hash('space-kept', 'Spaces are not trimmed', 'beta.', ' user-1 ')
hash('holdout-empty-identifier', 'The holdout uses the bare hash of an empty identifier', 'holdout-', '')
hash('holdout-user-3', 'Holdout of another user', 'holdout-', 'user-3')
hash('holdout-user-1', 'Holdout: the prefix has neither the flag key nor the holdout id', 'holdout-', 'user-1')

// ---- single property filters
export const matches = []
const MISSING = Symbol('missing')
const slug = (v) => (v === MISSING ? 'missing' : Array.isArray(v) && !v.length ? 'empty-array' : v && JSON.stringify(v) === '{}' ? 'object' : (typeof v === 'string' ? v || 'empty' : JSON.stringify(v))).toLowerCase().replace(/[^a-z0-9.]+/g, '-').replace(/^-|-$/g, '').slice(0, 24) || 'symbols'
const used = new Set()
const match = (operator, value, property, extra = {}, suffix = '') => {
    let name = `${operator ?? 'default'}-${slug(value)}-vs-${slug(property)}${suffix}`
    for (let n = 2; used.has(name); n++) name = `${operator ?? 'default'}-${slug(value)}-vs-${slug(property)}${suffix}-${n}`
    used.add(name)
    const filter = { key: 'p', type: 'person', value }
    if (operator) filter.operator = operator
    matches.push({ name, input: { filter, properties: property === MISSING ? {} : { p: property }, timezone: 'UTC', explicit_exact: false, null_counts_as_not_set: false, now: NOW, ...extra } })
}
const each = (op, value, props, extra, suffix) => props.forEach((p) => match(op, value, p, extra, suffix))

each(null, 'pro', ['pro', 'free'])
each('exact', 'Pro', ['pro', 'PRO', 'pro ', '', null, MISSING])
each('exact', ['pro', 'Team'], ['team', 'free', null, MISSING])
each('exact', [], ['pro', MISSING])
each('exact', '5', [5, '5', F('5.0'), '5.0'])
each('exact', F('5.0'), [5, '5', F('5.0'), '5.0'])
each('exact', 5, [F('5.0')])
each('is_not', '5', [F('5.0')])
each('icontains', '.0', [F('5.0'), 5])
each('exact', F('1e2'), [100, F('100.0')])
each('exact', 5, ['5', 5])
each('exact', 'true', [true, 'True', 1, false])
each('exact', true, ['true', true, 'yes'])
each('exact', [true], [true, 'true', false])
each('exact', false, [false, 'false', null, MISSING])
// A filter that holds only boolean-like values compares truth, not text. Only true, "true" and arrays of them are true.
const ODD = ['free', 0, 1, '', null, {}, [], ['true'], [true, 'x'], 'TRUE', true, 'false', false, MISSING]
each('exact', false, ['free', 0, 1, '', {}, [], ['true'], ['x'], true, 'TRUE'])
each('exact', 'false', ['free', 0, null, true])
each('exact', true, [[], ['true'], [true, 'TRUE'], ['true', 'x'], 1, 0, '1', '', null, {}, false, MISSING])
each('is_not', false, ODD)
each('is_not', true, ODD)
each('exact', [], ['true', true, [], false, 'false', '', null])
each('is_not', [], ['pro', true, [], null, MISSING])
each('exact', ['true', 'false'], ['true', 'false', 'free', true])
each('exact', [true, 'pro'], [true, 'pro', 'free', false])
each('exact', null, [null, 'null', MISSING])
each('exact', 'null', [null])
each('icontains', 'null', [null, 'x'])
each('icontains', 'ul', [null])
each('starts_with', 'nu', [null])
each('ends_with', 'ull', [null])
each('not_icontains', 'null', [null])
each('icontains', 'ru', [true])
each('regex', '^null$', [null])
each('regex', '^5\\.0$', [F('5.0')])
each('exact', 'a', [['a', 'b'], ['a']])
each('exact', 'STRASSE', ['straße'])
each('exact', 'É', ['é'])
each('is_not', 'pro', ['Pro', 'free', null, MISSING])
each('is_not', ['pro', 'team'], ['TEAM', 'free', MISSING])
each('is_set', 'is_set', ['x', '', null, false, MISSING])
each('is_not_set', 'is_not_set', ['x', null, MISSING])
each('icontains', 'a', [['a', 'b']])
each('exact', '1.0', [1, F('1.0')])
each('is_set', 'is_set', [null], { null_counts_as_not_set: true }, '-null-unset')
each('is_not_set', 'is_not_set', [null], { null_counts_as_not_set: true }, '-null-unset')
each('icontains', 'Exam', ['ada@example.com', 'none', 5, null, MISSING])
each('icontains', '3', [1234])
each('icontains', '', ['x'])
each('icontains', 'É', ['café'])
each('not_icontains', 'exam', ['ada@example.com', 'none', null, MISSING])
each('icontains_multi', ['foo', 'BAR'], ['a bar b', 'none'])
each('not_icontains_multi', ['foo', 'BAR'], ['a bar b', 'none', MISSING])
each('starts_with', 'Ada', ['ada@example.com', 'Bob', MISSING])
each('starts_with', 'É', ['été'])
each('ends_with', 'É', ['café'])
each('not_starts_with', 'ada', ['Ada', 'bob', MISSING])
each('ends_with', '.COM', ['ada@example.com', 'x.org', MISSING])
each('not_ends_with', '.com', ['a.COM', 'x.org', MISSING])
each('regex', '\\.com$', ['a.com', 'a.org', 'A.COM', null, MISSING])
each('regex', 'b', ['abc'])
each('regex', '^5$', [5])
each('regex', '(?i)PRO', ['pro'])
each('regex', '(', ['x('])
each('regex', '^(?!test)', ['testing', 'other'])
each('regex', '(a)\\1', ['aa', 'ab'])
each('not_regex', '\\.com$', ['a.com', 'a.org', MISSING])
each('not_regex', '\\.com$', [null])
each('not_regex', '(', ['x'])
each('gt', '5', [6, 5, '6', '10', 'abc', null, MISSING])
each('gt', 5, [5.1, '05.1'])
each('gte', '5', [5, '5', 4.9])
each('lt', '5', [4, '4', 5, 'abc', '', true, MISSING])
each('lte', '5', [5, '5.0', -1])
each('gt', 'abc', ['abd', 5])
each('gt', '1e3', [1001, 999])
each('min', '5', [5])
each('max', '5', [6])
each('between', [1, 10], [1, 10, 5, 0, '5', 'abc', MISSING])
each('between', [10, 1], [5])
each('between', [1], [1])
each('not_between', [1, 10], [1, 11, 'abc', MISSING])
each('is_date_before', '2025-01-01', ['2024-12-31', '2025-01-01', '2025-01-01T00:00:01Z', 1735603200, 1735603200000, '1735603200', 'nope', null, MISSING])
each('is_date_after', '2025-01-01', ['2025-01-02', '2025-01-01', '2024-12-31T23:59:59Z'])
each('is_date_exact', '2025-01-01', ['2025-01-01', '2025-01-01T00:00:00Z', '2025-01-01T10:00:00Z'])
each('is_date_before', '-7d', ['2025-06-23', '2025-06-25', '2025-06-24T11:59:59Z', '2025-06-24T12:00:01Z'])
each('is_date_after', '-24h', ['2025-07-01T00:00:00Z', '2025-06-30T11:00:00Z'])
each('is_date_after', '-1m', ['2025-06-02', '2025-05-31'])
each('is_date_after', '-1y', ['2024-07-02', '2024-06-30'])
each('is_date_after', '-2w', ['2025-06-18', '2025-06-16'])
each('is_date_after', '-99999d', ['2025-06-18'])
each('is_date_after', 'garbage', ['2025-06-18'])
each('is_date_after', '2025-06-30', ['2025-06-30T03:00:00Z', '2025-06-30T08:00:00Z'], { timezone: 'America/Los_Angeles' }, '-pacific')
each('is_date_after', '2025-06-30T00:00:00Z', ['2025-06-30T03:00:00Z'], { timezone: 'America/Los_Angeles' }, '-pacific')
for (const [op, value, props] of [
    ['semver_eq', '1.2.3', ['1.2.3', 'v1.2.3', '1.2.3-beta', '1.2', '1.2.3+build']], ['semver_eq', '1.2.0', ['1.2']], ['semver_neq', '1.2.3', ['1.2.4', '1.2.3', 'abc', MISSING]],
    ['semver_gt', '1.2.3', ['1.2.4', '1.10.0', '1.2.3', '1.2.3-beta', '1.2.3.4', 'abc']], ['semver_gte', '1.2.3', ['1.2.3', '01.02.03']], ['semver_lt', '1.2.3', ['1.2.3-alpha', '1.2.2']], ['semver_lte', '1.2.3', ['1.2.3']],
    ['semver_tilde', '1.2.3', ['1.2.9', '1.3.0', '1.2.2']], ['semver_caret', '1.2.3', ['1.9.0', '2.0.0']], ['semver_caret', '0.2.3', ['0.2.9', '0.3.0']], ['semver_wildcard', '1.2.*', ['1.2.7', '1.3.0']], ['semver_wildcard', '1.*', ['1.9.9']],
    // Ranges skip pre-releases, unless the filter itself names one of the same version.
    ['semver_tilde', '1.2.3', ['1.2.4-beta', '1.2.3-beta', '1.2']], ['semver_caret', '1.2.3', ['1.9.0-rc.1', '2.0.0-alpha']], ['semver_wildcard', '1.2.*', ['1.2.7-beta']],
    ['semver_tilde', '1.2.3-alpha', ['1.2.3-beta', '1.2.4-beta', '1.2.4']], ['semver_caret', '1.2.3-alpha', ['1.2.3-beta', '1.3.0-beta']], ['semver_gt', '1.2.3', ['1.3.0-beta']], ['semver_lt', '1.3.0', ['1.3.0-beta']],
]) each(op, value, props)
each('unknown_operator', 'x', ['x'])

// ---- whole flags
export const evaluations = []
const USER = 'user-1'
const flag = (key, filters, extra = {}) => ({ id: 1, team_id: 1, name: key, key, active: true, deleted: false, version: 1, ensure_experience_continuity: false, filters: { groups: [{ properties: [], rollout_percentage: 100 }], ...filters }, ...extra })
const person = (key, value, operator = 'exact', extra = {}) => ({ key, value, operator, type: 'person', ...extra })
const cond = (properties, rollout_percentage = 100, extra = {}) => ({ properties, rollout_percentage, ...extra })
const variants = (...v) => ({ multivariate: { variants: v.map(([key, rollout_percentage]) => ({ key, rollout_percentage })) } })
const evaluate = (name, description, flags, request = {}, extra = {}) => evaluations.push({ name, description, input: { flags, request: { distinct_id: USER, person_properties: {}, groups: {}, group_properties: {}, ...request }, timezone: 'UTC', ...extra } })
const AB = variants(['control', 50], ['test', 50])

evaluate('boolean-100', 'Fully rolled out', [flag('beta', {})])
evaluate('boolean-0', 'Rolled out to nobody', [flag('beta', { groups: [cond([], 0)] })])
evaluate('rollout-null', 'rollout_percentage null means 100', [flag('beta', { groups: [cond([], null)] })])
evaluate('no-groups', 'No condition sets', [flag('beta', { groups: [] })])
for (const user of ['user-1', 'user-2', 'user-3', 'user-4', 'user-5', 'user-6']) {
    evaluate(`rollout-50-${user}`, 'Half rolled out', [flag('beta', { groups: [cond([], 50)] })], { distinct_id: user })
    evaluate(`variants-${user}`, 'Four uneven variants', [flag('beta', variants(['a', 10], ['b', 20], ['c', 30], ['d', 40]))], { distinct_id: user })
}
evaluate('rollout-fraction', 'Fractional percentage', [flag('beta', { groups: [cond([], 41.5)] })])
evaluate('variants-below-100', 'Variants that add up to 20: on, but maybe without a variant', [flag('beta', variants(['a', 10], ['b', 10]))])
evaluate('variant-override', 'A condition pins a variant', [flag('beta', { ...AB, groups: [cond([person('plan', 'pro')], 100, { variant: 'test' }), cond([])] })], { person_properties: { plan: 'pro' } })
evaluate('variant-override-order', 'The hash of user-1 gives control; a later matching condition pins test', [flag('beta', { ...AB, groups: [cond([]), cond([], 100, { variant: 'test' })] })])
evaluate('variant-override-unknown', 'The pinned variant does not exist, so the variant is hashed', [flag('beta', { ...AB, groups: [cond([], 100, { variant: 'ghost' })] })])
evaluate('payload-boolean', 'Payload of a boolean flag is under "true"', [flag('beta', { payloads: { true: '{"a":1}' } })])
evaluate('payload-variant', 'Payload of the chosen variant', [flag('beta', { ...variants(['test', 100]), payloads: { test: '{"a":1}', control: '2' } })])
evaluate('payload-object', 'Payload stored as an object, not text', [flag('beta', { payloads: { true: { a: 1 } } })])
evaluate('payload-off', 'No payload when the flag is off', [flag('beta', { groups: [cond([], 0)], payloads: { true: '1' } })])
evaluate('inactive', 'An inactive flag', [flag('beta', {}, { active: false })])
evaluate('deleted', 'A deleted flag', [flag('beta', {}, { deleted: true })])
evaluate('conditions-any', 'Condition sets are ORed', [flag('beta', { groups: [cond([person('plan', 'x')]), cond([person('plan', 'pro')])] })], { person_properties: { plan: 'pro' } })
evaluate('properties-all', 'Properties in a set are ANDed', [flag('beta', { groups: [cond([person('plan', 'pro'), person('age', '18', 'gte')])] })], { person_properties: { plan: 'pro', age: 17 } })
evaluate('reason-rollout-over-properties', 'out_of_rollout_bound wins over no_condition_match', [flag('beta', { groups: [cond([], 0), cond([person('plan', 'x')])] })])
evaluate('distinct-id-property', 'distinct_id can be used as a property', [flag('beta', { groups: [cond([person('distinct_id', USER)])] })])
evaluate('property-missing', 'A property nobody sent', [flag('beta', { groups: [cond([person('plan', 'pro')])] })])
evaluate('property-missing-is-not', 'A negative operator on a missing property', [flag('beta', { groups: [cond([person('plan', 'pro', 'is_not')])] })])
evaluate('initial-property-filled', '$initial_* falls back to the current value', [flag('beta', { groups: [cond([person('$initial_utm_source', 'news')])] })], { person_properties: { $utm_source: 'news', utm_source: 'news' } })
evaluate('os-alias', '$os and $os_name', [flag('beta', { groups: [cond([person('$os_name', 'iOS')])] })], { person_properties: { $os: 'iOS' } })
evaluate('early-exit', 'early_exit stops after the first set whose properties match', [flag('beta', { early_exit: true, groups: [cond([], 0), cond([])] })])
evaluate('early-exit-off', 'The same without early_exit', [flag('beta', { groups: [cond([], 0), cond([])] })])
evaluate('negation', 'negation on a property', [flag('beta', { groups: [cond([person('plan', 'pro', 'exact', { negation: true })])] })], { person_properties: { plan: 'pro' } })

evaluate('distinct-id-empty-rollout-0', 'An empty identifier scores 0, and 0 <= 0 %, so it matches even here', [flag('beta', { groups: [cond([], 0)] })], { distinct_id: '' })
evaluate('distinct-id-empty-variants', 'An empty identifier gets the first variant', [flag('beta', { ...AB })], { distinct_id: '' })
evaluate('number-operator-on-text', 'A comparison that cannot be made is no match, not an error', [flag('beta', { groups: [cond([person('age', '5', 'gt')])] })], { person_properties: { age: 'abc' } })

// groups
const org = (key, value, operator = 'exact') => ({ key, value, operator, type: 'group', group_type_index: 0 })
const byOrg = { aggregation_group_type_index: 0 }
const types = { group_type_mapping: { organization: 0, project: 1 } }
evaluate('group-flag', 'Aggregated by organization: the group key is hashed', [flag('beta', { ...byOrg, groups: [cond([], 50)] })], { groups: { organization: 'acme' } }, types)
evaluate('group-flag-other', 'Another group key', [flag('beta', { ...byOrg, groups: [cond([], 50)] })], { groups: { organization: 'globex' } }, types)
evaluate('group-numeric-key', 'A numeric group key is hashed as text', [flag('beta', { ...byOrg, groups: [cond([], 50)] })], { groups: { organization: 123 } }, types)
evaluate('group-missing', 'No group in the request', [flag('beta', byOrg)], {}, types)
evaluate('group-null-key', 'A null group key', [flag('beta', { ...byOrg, groups: [cond([], 0)] })], { groups: { organization: null } }, types)
evaluate('group-property', 'Group property from the request', [flag('beta', { ...byOrg, groups: [cond([org('size', '10', 'gte')])] })], { groups: { organization: 'acme' }, group_properties: { organization: { size: 12 } } }, types)
evaluate('group-condition-only', 'One condition by group, one by person', [flag('beta', { groups: [cond([org('size', '10')], 100, byOrg), cond([], 0, { aggregation_group_type_index: null })] })], { groups: { organization: 'acme' }, group_properties: { organization: { size: '10' } } }, types)
evaluate('group-variant', 'The variant is chosen by group key', [flag('beta', { ...byOrg, ...AB })], { groups: { organization: 'acme' } }, types)

evaluate('group-empty-key', 'An empty group key is no group', [flag('beta', { ...byOrg, groups: [cond([], 100)] })], { groups: { organization: '' } }, types)
evaluate('group-key-property', '$group_key is a property of every group in the request', [flag('beta', { ...byOrg, groups: [cond([org('$group_key', 'acme')])] })], { groups: { organization: 'acme' } }, types)
evaluate('group-key-property-overwritten', 'A $group_key sent in group_properties is replaced', [flag('beta', { ...byOrg, groups: [cond([org('$group_key', 'acme')])] })], { groups: { organization: 'acme' }, group_properties: { organization: { $group_key: 'other' } } }, types)
evaluate('group-key-property-number', '$group_key of a numeric key', [flag('beta', { ...byOrg, groups: [cond([org('$group_key', '123')])] })], { groups: { organization: 123 } }, types)
evaluate('group-stored', 'A stored group property', [flag('beta', { ...byOrg, groups: [cond([org('size', '12')])] })], { groups: { organization: 'acme' } }, { ...types, stored_groups: [{ group_type_index: 0, group_key: 'acme', group_properties: { size: 12 } }] })
evaluate('group-unknown-type', 'A group type the project does not have', [flag('beta', byOrg)], { groups: { team: 'x' } }, types)

// stored people
const stored = (properties) => ({ stored_person: { properties } })
const isPro = [flag('beta', { groups: [cond([person('plan', 'pro')])] })]
evaluate('person-stored', 'A stored property', isPro, {}, stored({ plan: 'pro' }))
evaluate('person-stored-overridden', 'person_properties wins over the stored value', isPro, { person_properties: { plan: 'free' } }, stored({ plan: 'pro' }))
evaluate('person-stored-overridden-null', 'Also when it is null', isPro, { person_properties: { plan: null } }, stored({ plan: 'pro' }))
evaluate('person-stored-known-absent', 'A stored property the request declares absent', isPro, { person_property_keys_known_absent: ['plan'] }, stored({ plan: 'pro' }))
evaluate('distinct-id-explicit', 'person_properties.distinct_id wins for conditions', [flag('beta', { groups: [cond([person('distinct_id', 'other')])] })], { person_properties: { distinct_id: 'other' } })
evaluate('distinct-id-explicit-rollout', 'The rollout still hashes the distinct_id of the request: user-1 is inside 50 %, user-4 is not', [flag('beta', { groups: [cond([], 50)] })], { person_properties: { distinct_id: 'user-4' } })
const country = [flag('beta', { groups: [cond([person('$geoip_country_code', 'GB')])] })]
const LONDON = { headers: { 'x-forwarded-for': '81.2.69.142' } }
evaluate('geoip', '$geoip_* properties come from the address of the request', country, {}, LONDON)
evaluate('geoip-disable', 'geoip_disable', country, { geoip_disable: true }, LONDON)
evaluate('geoip-explicit', 'A $geoip_* property in the request wins', country, { person_properties: { $geoip_country_code: 'DE' } }, LONDON)

// runtime and tags
const four = [flag('client-only', {}, { evaluation_runtime: 'client' }), flag('server-only', {}, { id: 2, evaluation_runtime: 'server' }), flag('all', {}, { id: 3, evaluation_runtime: 'all' }), flag('unset', {}, { id: 4 })]
for (const [n, d, request, headers] of [
    ['client', 'evaluation_runtime client', { evaluation_runtime: 'client' }], ['server', 'evaluation_runtime server', { evaluation_runtime: 'server' }],
    ['all', 'evaluation_runtime all', { evaluation_runtime: 'all' }], ['unknown-value', 'Another evaluation_runtime', { evaluation_runtime: 'edge' }],
    ['explicit-wins', 'evaluation_runtime against the User-Agent', { evaluation_runtime: 'server' }, { 'user-agent': 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36' }],
    ['guess-browser', 'A browser User-Agent', {}, { 'user-agent': 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36' }],
    ['guess-node', 'posthog-node', {}, { 'user-agent': 'posthog-node/6.13.3' }], ['guess-python', 'posthog-python', {}, { 'user-agent': 'posthog-python/8.20.1' }],
    ['guess-ios', 'posthog-ios', {}, { 'user-agent': 'posthog-ios/3.30.0' }], ['guess-android', 'posthog-android', {}, { 'user-agent': 'posthog-android/3.20.0' }],
    ['guess-react-native', 'posthog-react-native', {}, { 'user-agent': 'posthog-react-native/5.6.0' }], ['guess-plain-node', 'The User-Agent of fetch in Node, as posthog-js-lite sends', {}, { 'user-agent': 'node' }],
    ['guess-curl', 'curl', {}, { 'user-agent': 'curl/8.9.0' }], ['guess-none', 'No header to guess from: flags for one runtime are left out', {}],
    ['guess-origin', 'Only Origin', {}, { origin: 'https://app.example.com' }], ['guess-referer', 'Only Referer', {}, { referer: 'https://app.example.com/' }],
    ['guess-sec-fetch-mode', 'Only Sec-Fetch-Mode', {}, { 'sec-fetch-mode': 'cors' }], ['guess-sec-fetch-site', 'Only Sec-Fetch-Site', {}, { 'sec-fetch-site': 'cross-site' }],
]) evaluate(`runtime-${n}`, d, four, request, headers ? { headers } : {})
const tagged = [flag('app-tag', {}, { evaluation_tags: ['app'] }), flag('two-tags', {}, { id: 2, evaluation_tags: ['app', 'docs'] }), flag('docs-tag', {}, { id: 3, evaluation_tags: ['docs'] }), flag('no-tag', {}, { id: 4 })]
evaluate('tags-app', 'evaluation_contexts: flags with one of these tags or without any', tagged, { evaluation_contexts: ['app'] })
evaluate('tags-old-name', 'evaluation_environments is the older name', tagged, { evaluation_environments: ['docs'] })
evaluate('tags-empty', 'An empty list', tagged, { evaluation_contexts: [] })
evaluate('tags-absent', 'No evaluation_contexts', tagged)

// bucketing, continuity
const device = { bucketing_identifier: 'device_id' }
evaluate('device-bucketing', 'Hashed by $device_id', [flag('beta', { groups: [cond([], 50)] }, device)], { $device_id: 'device-1' })
evaluate('device-bucketing-2', 'Hashed by another $device_id', [flag('beta', { groups: [cond([], 50)] }, device)], { $device_id: 'device-2' })
evaluate('device-bucketing-missing', 'No device id, partial rollout', [flag('beta', { groups: [cond([], 50)] }, device)])
evaluate('device-bucketing-missing-100', 'No device id, full rollout', [flag('beta', {}, device)])
evaluate('device-bucketing-missing-variant', 'No device id, multivariate', [flag('beta', AB, device)])
evaluate('device-bucketing-missing-variant-100', 'No device id, a variant that covers 100 %', [flag('beta', variants(['only', 100]), device)])
evaluate('device-bucketing-missing-variant-0-100', 'No device id, the second variant covers 100 %', [flag('beta', variants(['none', 0], ['only', 100]), device)])
evaluate('device-bucketing-missing-pinned', 'No device id, pinned variant', [flag('beta', { ...AB, groups: [cond([], 100, { variant: 'test' })] }, device)])
const cont = { ensure_experience_continuity: true }
evaluate('continuity-stored', 'A stored hash key replaces the distinct id', [flag('beta', { groups: [cond([], 50)] }, cont)], { distinct_id: 'user-4' }, { stored_hash_key_overrides: { beta: 'user-1' } })
evaluate('continuity-stored-other-flag', 'Overrides are per flag', [flag('beta', { groups: [cond([], 50)] }, cont)], { distinct_id: 'user-4' }, { stored_hash_key_overrides: { other: 'user-1' } })
evaluate('continuity-anon', '$anon_distinct_id is hashed when nothing is stored', [flag('beta', { groups: [cond([], 50)] }, cont)], { distinct_id: 'user-4', $anon_distinct_id: 'user-1' })
evaluate('continuity-off', '$anon_distinct_id is ignored without continuity', [flag('beta', { groups: [cond([], 50)] })], { distinct_id: 'user-4', $anon_distinct_id: 'user-1' })

// holdout, early access
evaluate('holdout-in', 'Inside a 100 % holdout', [flag('beta', { ...AB, holdout: { id: 42, exclusion_percentage: 100 } })])
evaluate('holdout-out', 'Holdout of 0 %', [flag('beta', { ...AB, holdout: { id: 42, exclusion_percentage: 0 } })])
for (const id of ['example_id', 'example_id2']) evaluate(`holdout-70-${id.replace('_', '-')}`, "PostHog's test_feature_flag_with_new_holdout_format: 70 % holdout", [flag('flag-with-gt-filter', { groups: [cond([person('$some_prop', 4, 'gt')])], holdout: { id: 1, exclusion_percentage: 70 }, ...variants(['first-variant', 50], ['second-variant', 25], ['third-variant', 25]) })], { distinct_id: id, person_properties: { $some_prop: 5 } })
evaluate('holdout-legacy-groups', 'The old holdout_groups key', [flag('beta', { ...AB, holdout_groups: [{ properties: [], rollout_percentage: 100, variant: 'holdout-1' }] })])
for (const [n, v] of [['true', true], ['text', 'true'], ['false', false], ['absent', undefined]])
    evaluate(`enrollment-${n}`, 'Early access enrolment beats a 0 % rollout', [flag('beta', { feature_enrollment: true, groups: [cond([], 0)] })], { person_properties: v === undefined ? {} : { '$feature_enrollment/beta': v } })

// hash('holdout-', …) is 0.93 for the empty id, 0.18 for user-1 and 0.93 for user-3: see flags/hash
evaluate('holdout-empty-id', 'An empty id is hashed for the holdout, unlike for rollout and variant: its 0.93 is outside 50 %', [flag('beta', { ...AB, holdout: { id: 42, exclusion_percentage: 50 } })], { distinct_id: '' })
evaluate('holdout-empty-id-in', 'The same inside 95 %', [flag('beta', { ...AB, holdout: { id: 42, exclusion_percentage: 95 } })], { distinct_id: '' })
evaluate('holdout-continuity-stored', 'The holdout hashes the distinct id, not the stored key', [flag('beta', { ...AB, holdout: { id: 42, exclusion_percentage: 50 } }, cont)], { distinct_id: 'user-3' }, { stored_hash_key_overrides: { beta: 'user-1' } })
evaluate('holdout-continuity-anon', 'A holdout and $anon_distinct_id', [flag('beta', { ...AB, holdout: { id: 42, exclusion_percentage: 50 } }, cont)], { distinct_id: 'user-3', $anon_distinct_id: 'user-1' })
evaluate('holdout-device', 'A holdout of a flag bucketed by device', [flag('beta', { ...AB, holdout: { id: 42, exclusion_percentage: 50 } }, device)], { distinct_id: 'user-3', $device_id: 'user-1' })

// cohorts
const inCohort = (id, extra = {}) => ({ key: 'id', type: 'cohort', value: id, operator: 'in', ...extra })
const cohort = (id, values, extra = {}) => ({ id, team_id: 1, name: `c${id}`, deleted: false, is_calculating: false, errors_calculating: 0, is_static: false, groups: [], filters: { properties: { type: 'OR', values } }, ...extra })
const pro = [{ type: 'AND', values: [person('plan', 'pro')] }]
const cf = (f) => [flag('beta', { groups: [cond([f])] })]
evaluate('cohort-in', 'Dynamic cohort, member', cf(inCohort(7)), { person_properties: { plan: 'pro' } }, { cohorts: [cohort(7, pro)] })
evaluate('cohort-in-no', 'Dynamic cohort, not a member', cf(inCohort(7)), { person_properties: { plan: 'free' } }, { cohorts: [cohort(7, pro)] })
evaluate('cohort-not-in', 'not_in', cf(inCohort(7, { operator: 'not_in' })), { person_properties: { plan: 'free' } }, { cohorts: [cohort(7, pro)] })
evaluate('cohort-not-in-member', 'not_in, member', cf(inCohort(7, { operator: 'not_in' })), { person_properties: { plan: 'pro' } }, { cohorts: [cohort(7, pro)] })
evaluate('cohort-no-operator', 'A cohort filter without an operator', cf(inCohort(7, { operator: undefined })), { person_properties: { plan: 'pro' } }, { cohorts: [cohort(7, pro)] })
evaluate('cohort-negation-on-filter', 'negation on the cohort filter of a flag', cf(inCohort(7, { negation: true })), { person_properties: { plan: 'pro' } }, { cohorts: [cohort(7, pro)] })
evaluate('cohort-negation-nested', 'negation on a cohort inside a cohort', cf(inCohort(8)), { person_properties: { plan: 'pro' } }, { cohorts: [cohort(7, pro), cohort(8, [{ type: 'AND', values: [inCohort(7, { negation: true })] }])] })
evaluate('cohort-negation-inside', 'negation on a property inside a cohort', cf(inCohort(7)), { person_properties: { plan: 'free' } }, { cohorts: [cohort(7, [{ type: 'AND', values: [person('plan', 'pro', 'exact', { negation: true })] }])] })
evaluate('cohort-nested', 'A cohort inside a cohort', cf(inCohort(8)), { person_properties: { plan: 'pro' } }, { cohorts: [cohort(7, pro), cohort(8, [{ type: 'AND', values: [inCohort(7)] }])] })
evaluate('cohort-static-member', 'Static cohort, member', cf(inCohort(9)), {}, { cohorts: [cohort(9, [], { is_static: true })], cohort_memberships: { 9: true } })
evaluate('cohort-static-other', 'Static cohort, not a member', cf(inCohort(9)), {}, { cohorts: [cohort(9, [], { is_static: true })], cohort_memberships: { 9: false } })
evaluate('cohort-unknown', 'The cohort does not exist', cf(inCohort(99)), {}, { cohorts: [] })
evaluate('cohort-id-text', 'The cohort id as text', cf(inCohort('7')), { person_properties: { plan: 'pro' } }, { cohorts: [cohort(7, pro)] })

// flag dependencies
const dep = (id, value) => ({ key: String(id), type: 'flag', value, operator: 'flag_evaluates_to' })
const on = flag('base', {}, { id: 2 })
const off = flag('base', { groups: [cond([], 0)] }, { id: 2 })
const multi = flag('base', variants(['test', 100]), { id: 2 })
for (const [n, b, v] of [['true', on, true], ['true-off', off, true], ['false-off', off, false], ['true-variant', multi, true], ['variant', multi, 'test'], ['variant-other', multi, 'control']])
    evaluate(`dependency-${n}`, 'A flag that depends on another flag', [flag('beta', { groups: [cond([dep(2, v)])] }), b])
evaluate('dependency-missing', 'The other flag does not exist', [flag('beta', { groups: [cond([dep(5, true)])] })])
evaluate('dependency-missing-false', 'flag_evaluates_to false on a flag that does not exist', [flag('beta', { groups: [cond([dep(5, false)])] })])
evaluate('dependency-cycle', 'Two flags that depend on each other, one independent flag', [flag('a', { groups: [cond([dep(2, true)])] }), flag('b', { groups: [cond([dep(1, true)])] }, { id: 2 }), flag('c', {}, { id: 3 })])
evaluate('dependency-self', 'A flag that depends on itself', [flag('a', { groups: [cond([dep(1, false)])] }), flag('c', {}, { id: 3 })])
evaluate('dependency-on-cycle', 'd depends on a, which is in a cycle with b; e depends on d', [flag('a', { groups: [cond([dep(2, true)])] }), flag('b', { groups: [cond([dep(1, true)])] }, { id: 2 }), flag('c', {}, { id: 3 }), flag('d', { groups: [cond([dep(1, false)])] }, { id: 4 }), flag('e', { groups: [cond([dep(4, false)])] }, { id: 5 })])
evaluate('dependency-missing-transitive', 'c depends on b, b on a flag that does not exist. All conditions ask for false', [flag('b', { groups: [cond([dep(9, false)])] }, { id: 2 }), flag('c', { groups: [cond([dep(2, false)])] }, { id: 3 }), flag('d', { groups: [cond([dep(3, false)])] }, { id: 4 }), flag('free', {}, { id: 5 })])
evaluate('dependency-missing-other-condition', 'The condition without the missing dependency would match', [flag('beta', { groups: [cond([dep(9, true)]), cond([])] })])
// A flag that exists but is left out of the request counts as false for the flags that depend on it.
const base = (extra, filters = {}) => flag('base', filters, { id: 2, ...extra })
for (const [n, d, b, request, extra] of [
    ['disabled', 'a disabled flag', base({ active: false })],
    ['deleted', 'a deleted flag, which is the same as none', base({ deleted: true })],
    ['runtime', 'a flag for another runtime', base({ evaluation_runtime: 'server' }), { evaluation_runtime: 'client' }],
    ['tag', 'a flag with another tag', base({ evaluation_tags: ['docs'] }), { evaluation_contexts: ['app'] }],
]) for (const v of [true, false]) evaluate(`dependency-${n}-${v}`, `Asks for ${v} from ${d}`, [flag('beta', { groups: [cond([dep(2, v)])] }), b], request)
evaluate('dependency-disabled-transitive', 'c asks for false from b, b asks for true from a disabled flag', [flag('b', { groups: [cond([dep(2, true)])] }, { id: 3 }), flag('c', { groups: [cond([dep(3, false)])] }, { id: 4 }), base({ active: false })])
evaluate('flag-keys', 'flag_keys also evaluates what the flag depends on', [flag('beta', { groups: [cond([dep(2, true)])] }), on, flag('other', {}, { id: 3 })], { flag_keys: ['beta'] })
evaluate('regex-invalid', 'Invalid regex in a flag', [flag('beta', { groups: [cond([person('plan', '(', 'regex')])] })], { person_properties: { plan: '(' } })
evaluate('operator-unknown', 'An operator this version does not know', [flag('beta', { groups: [cond([person('plan', 'x', 'future_operator')])] })], { person_properties: { plan: 'x' } })

// ---- the project behind the cases in http/flags, http/decide, http/flags-definitions and http/remote-config
const T = 'phc_fixture_project_token'
const beta = flag('beta', {
    groups: [cond([person('plan', ['pro'])])], ...variants(['control', 0], ['test', 100]), payloads: { test: '{"color":"blue"}', true: '{"color":"blue"}' },
}, { name: 'Beta', version: 3, evaluation_runtime: 'all', is_remote_configuration: true })
const definition = ({ is_remote_configuration, ...f }) => ({ ...f, bucketing_identifier: null, evaluation_contexts: [], has_experiment: false })
const remoteOnly = flag('remote-only', { groups: [cond([inCohort(99)])] }, { id: 2, name: 'Decided by a static cohort', version: 1, evaluation_runtime: 'all' })
export const project = {
    description: 'The project behind the cases in http/flags, http/decide, http/flags-definitions and http/remote-config',
    token: T, other_tokens: { phc_fixture_quota_flags: 'over its flag quota' }, secret_key: 'phs_fixture_secret_key', personal_key: 'phx_fixture_personal_key',
    secret_key_of_a_project_without_definitions: 'phs_fixture_no_definitions',
    timezone: 'UTC', group_type_mapping: { organization: 0, project: 1 },
    flags: [beta, remoteOnly, flag('off', { groups: [cond([], 0)] }, { id: 3, name: 'Off', version: 1 }),
        flag('retired', { payloads: { true: '1' } }, { id: 4, name: 'Inactive', active: false, is_remote_configuration: true }), flag('no-payload', {}, { id: 5, name: 'No payload', is_remote_configuration: true })],
    cohorts: [cohort(99, [], { is_static: true })], cohort_memberships: { 99: true }, stored_person: { distinct_ids: ['user-1'], properties: {} },
    config: {
        supportedCompression: ['gzip', 'gzip-js'], hasFeatureFlags: true, captureDeadClicks: false, capturePerformance: false, autocapture_opt_out: false, autocaptureExceptions: false,
        analytics: { endpoint: '/i/v0/e/' }, elementsChainAsString: true, errorTracking: { autocaptureExceptions: false, suppressionRules: [] }, logs: { captureConsoleLogs: false },
        sessionRecording: false, heatmaps: false, conversations: false, surveys: false, productTours: false, defaultIdentifiedOnly: true, siteApps: [],
    },
    definitions_etag: 'fixture-1',
    definitions: { flags: [definition(beta), definition(remoteOnly)], group_type_mapping: { 0: 'organization', 1: 'project' }, cohorts: {}, minimal_flag_called_events: false, property_matching_version: 1, null_counts_as_not_set: false, timezone: 'UTC' },
}

// ---- other requests to that project
export const calls = []
const call = (path, name, description, { method = 'GET', query = [], headers = {}, body: b } = {}) => calls.push({ name, description,
    request: { method, path, query, headers, body_encoding: b === undefined ? 'none' : Buffer.isBuffer(b) ? 'base64' : 'utf8', body: b === undefined ? null : Buffer.isBuffer(b) ? b.toString('base64') : typeof b === 'string' ? b : JSON.stringify(b) } })
const JSON_TYPE = { 'content-type': 'application/json' }
const PRE = { origin: 'https://app.example.com', 'access-control-request-method': 'POST', 'access-control-request-headers': 'content-type,x-custom' }
const ask = { token: T, distinct_id: USER, person_properties: { plan: 'pro' } }
const post = (o = {}) => ({ method: 'POST', headers: JSON_TYPE, body: ask, ...o })
const V = (v) => (v === undefined ? [] : [['v', v]])
call('/flags/', 'method-get', 'GET', { query: V('2') })
call('/flags/', 'method-get-token', 'GET with the fields in the query', { query: [...V('2'), ['token', T], ['distinct_id', USER]] })
call('/flags/', 'method-head', 'HEAD', { method: 'HEAD', query: V('2') })
call('/flags/', 'method-put', 'PUT', post({ method: 'PUT' }))
call('/flags/', 'options-bare', 'OPTIONS without preflight headers', { method: 'OPTIONS' })
call('/flags/', 'preflight', 'CORS preflight', { method: 'OPTIONS', headers: PRE })
call('/flags/', 'cors-post', 'Cross-origin POST', post({ query: V('2'), headers: { ...JSON_TYPE, origin: 'https://app.example.com' } }))
call('/flags', 'no-slash', 'Alias without a slash', post({ query: V('2') }))
for (const [n, q] of [['v-absent', []], ['v1', V('1')], ['v3', V('3')], ['v4', V('4')], ['v5', V('5')], ['v-text', V('x')], ['v2-config', [...V('2'), ['config', 'true']]], ['v4-config', [...V('4'), ['config', 'true']]], ['v-absent-no-config', [['config', 'false']]]])
    call('/flags/', `query-${n}`, `Response shape for ${q.map((x) => x.join('=')).join('&') || 'no query'}`, post({ query: q }))
call('/flags/', 'config-only', 'disable_flags with config', post({ query: [...V('2'), ['config', 'true']], body: { token: T, disable_flags: true } }))
call('/flags/', 'unknown-token', 'A project that does not exist', post({ query: V('2'), body: { ...ask, token: 'phc_fixture_unknown' } }))
call('/flags/', 'quota', 'A project over its flag quota', post({ query: V('2'), body: { ...ask, token: 'phc_fixture_quota_flags' } }))
call('/flags/', 'text-plain', 'Content-Type text/plain', post({ query: V('2'), headers: { 'content-type': 'text/plain' } }))
call('/flags/', 'other-content-type', 'Another Content-Type', post({ query: V('2'), headers: { 'content-type': 'application/xml' } }))
call('/flags/', 'no-content-type', 'No Content-Type', post({ query: V('2'), headers: {} }))
const b64 = Buffer.from(JSON.stringify(ask)).toString('base64')
call('/flags/', 'form', 'Form with base64 data', post({ query: V('2'), headers: { 'content-type': 'application/x-www-form-urlencoded' }, body: 'data=' + encodeURIComponent(b64) }))
call('/flags/', 'base64', 'base64 without a hint', post({ query: V('2'), headers: { 'content-type': 'text/plain' }, body: b64 }))
call('/flags/', 'gzip-header', 'gzip with Content-Encoding', post({ query: V('2'), headers: { ...JSON_TYPE, 'content-encoding': 'gzip' }, body: zlib.gzipSync(JSON.stringify(ask), { level: 9 }) }))
call('/flags/', 'gzip-hint', 'gzip with compression=gzip-js', post({ query: [...V('2'), ['compression', 'gzip-js']], headers: { 'content-type': 'text/plain' }, body: zlib.gzipSync(JSON.stringify(ask), { level: 9 }) }))
for (const v of [undefined, '1', '2', '3', '4']) for (const proxy of [true, false])
    call('/decide/', `${proxy ? 'proxy-' : ''}v${v ?? '-absent'}`, `/decide/ ${v ? 'v=' + v : 'without v'}${proxy ? ', with the header that PostHog\'s proxy adds' : ''}`, post({ query: V(v), headers: { ...JSON_TYPE, ...(proxy ? { 'x-original-endpoint': 'decide' } : {}) } }))
const DEF = '/flags/definitions'
const secret = { authorization: 'Bearer phs_fixture_secret_key' }
const personal = { authorization: 'Bearer phx_fixture_personal_key' }
const token = [['token', T]]
call(DEF, 'secret-key', 'Secret key', { headers: secret })
call(DEF, 'personal-key', 'Personal key with token', { headers: personal, query: token })
call(DEF, 'personal-key-no-token', 'Personal key without token', { headers: personal })
call(DEF, 'personal-key-unknown-project', 'Personal key and the token of no project', { headers: personal, query: [['token', 'phc_fixture_unknown']] })
call(DEF, 'if-none-match', 'If-None-Match with the current ETag', { headers: { ...secret, 'if-none-match': 'W/"fixture-1"' } })
call(DEF, 'if-none-match-old', 'If-None-Match with an old ETag', { headers: { ...secret, 'if-none-match': 'W/"fixture-0"' } })
call(DEF, 'no-auth', 'No Authorization', { query: token })
call(DEF, 'project-token', 'The project token is not enough', { headers: { authorization: `Bearer ${T}` } })
call(DEF, 'unknown-key', 'A key that does not exist', { headers: { authorization: 'Bearer phs_fixture_unknown' } })
call(DEF, 'not-ready', 'Definitions not in the cache', { headers: { authorization: 'Bearer phs_fixture_no_definitions' } })
call(DEF, 'method-post', 'POST', { method: 'POST', headers: secret })
call(DEF, 'method-head', 'HEAD', { method: 'HEAD', headers: secret })
call(DEF, 'options-bare', 'OPTIONS without preflight headers', { method: 'OPTIONS' })
call(DEF, 'preflight', 'CORS preflight', { method: 'OPTIONS', headers: PRE })
const rc = (key, id = '@current') => `/api/projects/${id}/feature_flags/${key}/remote_config`
call(rc('beta'), 'secret-key', 'Payload of a remote config flag', { headers: secret, query: token })
call(rc('1'), 'by-id', 'By flag id', { headers: secret, query: token })
call(rc('retired'), 'inactive', 'An inactive flag', { headers: secret, query: token })
call(rc('no-payload'), 'no-payload', 'A flag without payload', { headers: secret, query: token })
call(rc('off'), 'not-remote-config', 'A flag that is not remote config', { headers: secret, query: token })
call(rc('ghost'), 'unknown-flag', 'A flag that does not exist', { headers: secret, query: token })
call(rc('beta'), 'no-auth', 'No Authorization', { query: token })
call(rc('beta'), 'project-token', 'The project token is not enough', { headers: { authorization: `Bearer ${T}` }, query: token })
call(rc('beta'), 'unknown-key', 'A key that does not exist', { headers: { authorization: 'Bearer phs_fixture_unknown' }, query: token })
call(rc('beta'), 'key-of-other-project', 'A secret key of another project', { headers: { authorization: 'Bearer phs_fixture_no_definitions' }, query: token })
call(rc('beta'), 'unknown-token', 'The token of no project', { headers: secret, query: [['token', 'phc_fixture_unknown']] })
call(rc('beta'), 'method-post', 'POST', { method: 'POST', headers: secret, query: token })
call(rc('beta'), 'method-head', 'HEAD', { method: 'HEAD', headers: secret, query: token })
call(rc('beta'), 'options-bare', 'OPTIONS without preflight headers', { method: 'OPTIONS' })
call(rc('beta'), 'preflight', 'CORS preflight', { method: 'OPTIONS', headers: PRE })

// ---- /flags/ request bodies
export const requests = []
const body = (name, description, b, o = {}) => requests.push({ name, description, body: typeof b === 'string' ? b : JSON.stringify(b), ...o })
body('minimal', 'Smallest valid request', { token: T, distinct_id: USER })
body('api-key', 'api_key instead of token', { api_key: T, distinct_id: USER })
body('dollar-fields', 'Dollar aliases', { $token: T, $distinct_id: USER, $groups: { organization: 'acme' }, $group_properties: { organization: { size: 1 } }, $properties: { plan: 'pro' } })
body('no-token', 'No token', { distinct_id: USER })
body('no-distinct-id', 'No distinct_id', { token: T })
body('empty-distinct-id', 'Empty distinct_id', { token: T, distinct_id: '' })
body('null-distinct-id', 'distinct_id null', { token: T, distinct_id: null })
body('number-distinct-id', 'distinct_id as a number', { token: T, distinct_id: 5 })
body('object-distinct-id', 'distinct_id as an object', { token: T, distinct_id: { a: 1 } })
body('long-distinct-id', 'distinct_id of 201 characters', { token: T, distinct_id: 'a'.repeat(201) })
body('nan', 'NaN from old Python clients', `{"token":"${T}","distinct_id":"${USER}","person_properties":{"a":NaN,"b":Infinity}}`)
body('number-group-key', 'A numeric group key', { token: T, distinct_id: USER, groups: { organization: 5 } })
body('null-group-key', 'A null group key', { token: T, distinct_id: USER, groups: { organization: null } })
body('invalid-json', 'Truncated JSON', '{"token":')
body('empty', 'Empty body', '')
body('disable-flags', 'disable_flags needs no distinct_id', { token: T, disable_flags: true })
body('flag-keys', 'Selected flags', { token: T, distinct_id: USER, flag_keys_to_evaluate: ['beta'] })
