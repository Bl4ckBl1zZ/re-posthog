// A large project, made with SQL: persons with about 1 KB of properties, more distinct
// ids than persons, groups of every type, and a month of events. All of it is invented.
import type { Accounts } from "../../tools/test/lib/seed.ts";
import type { Stack } from "../../tools/test/lib/stack.ts";

export interface Size {
  persons: number;
  /** Every type of the first project. The other projects have a quarter of it. */
  groups: number;
  events: number;
  /** Anonymous ids whose events were stored before they were identified. */
  overrides: number;
}

const FIRST_ID = 10_000_000;

/** The uuid of person `n`, the same in both databases. */
export const personUuid = "md5('person ' || n)::uuid";
const uuidOf = (name: string) =>
  `toUUID(replaceRegexpOne(lower(hex(MD5(concat('${name} ', toString(n))))), '^(.{8})(.{4})(.{4})(.{4})(.{12})$', '\\\\1-\\\\2-\\\\3-\\\\4-\\\\5'))`;

export async function seedLarge(stack: Stack, accounts: Accounts, size: Size) {
  const [team] = accounts.teams;
  // More in one transaction can be too much for the memory of Postgres.
  const step = 25_000;
  for (let from = 1; from <= size.persons; from += step) {
    const to = Math.min(size.persons, from + step - 1);
    await stack.sql(`
      INSERT INTO persons (id, team_id, uuid, properties, is_identified, version, created_at) OVERRIDING SYSTEM VALUE
      SELECT ${FIRST_ID} + n, ${team.id}, ${personUuid},
        jsonb_strip_nulls(jsonb_build_object(
          'email', CASE WHEN n % 2 = 0 THEN 'person-' || n || '@company-' || n % 5000 || '.example' END,
          'name', CASE WHEN n % 4 = 0 THEN initcap(substr(md5('first ' || n), 1, 7)) || ' ' || initcap(substr(md5('last ' || n), 1, 9)) END,
          'plan', (ARRAY['free', 'free', 'free', 'team', 'business'])[1 + n % 5], 'seats', n % 40,
          '$initial_current_url', 'https://shop.example.com/products/' || md5('page ' || n % 700) || '?ref=' || n % 90,
          '$initial_referrer', 'https://www.example.org/search', '$initial_referring_domain', 'www.example.org',
          '$initial_utm_source', CASE WHEN n % 3 = 0 THEN 'newsletter-' || n % 60 END, '$initial_browser', 'Chrome',
          '$initial_browser_version', 100 + n % 40, '$initial_os', (ARRAY['Windows', 'Mac OS X', 'Linux', 'iOS'])[1 + n % 4],
          '$initial_device_type', 'Desktop', '$initial_screen_width', 1920, '$initial_screen_height', 1080,
          '$current_url', 'https://shop.example.com/account/' || n % 900, '$browser', 'Chrome', '$browser_version', 143,
          '$os', (ARRAY['Windows', 'Mac OS X', 'Linux', 'iOS'])[1 + n % 4], '$os_version', '10.0', '$device_type', 'Desktop',
          '$raw_user_agent', 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36',
          '$geoip_city_name', 'City ' || n % 400, '$geoip_country_code', (ARRAY['DE', 'FR', 'US', 'PT', 'JP'])[1 + n % 5],
          'signed_up_at', to_char(now() - n % 700 * interval '1 day', 'YYYY-MM-DD'))),
        n % 2 = 0, 1700000000000000 + n,
        -- As after a move: in another order than the ids.
        now() - (n * 7919::bigint % ${size.persons}) * interval '40 seconds'
      FROM generate_series(${from}, ${to}) AS n;
      INSERT INTO person_distinct_ids (team_id, distinct_id, person_id, version)
      SELECT ${team.id}, 'user-' || n, ${FIRST_ID} + n, 1700000000000000 + n FROM generate_series(${from}, ${to}) AS n
      UNION ALL
      SELECT ${team.id}, md5('anonymous ' || n)::uuid::text, ${FIRST_ID} + n, 1700000000000000 + n
      FROM generate_series(${from}, ${to}) AS n WHERE n % 2 = 0;`);
  }
  await stack.sql(`SELECT setval(pg_get_serial_sequence('persons', 'id'), ${FIRST_ID + size.persons + 1});`);
  for (const [index, { id }] of accounts.teams.entries()) {
    await stack.sql(`
      INSERT INTO group_types (project_id, type_index, group_type)
      SELECT ${id}, n, (ARRAY['company', 'workspace', 'instance', 'server', 'region'])[n + 1] FROM generate_series(0, 4) AS n;
      INSERT INTO groups (team_id, type_index, group_key, properties, version, created_at)
      SELECT ${id}, type, 'group-' || n, jsonb_build_object('name', 'Group ' || substr(md5(type || ' ' || n), 1, 10),
          'industry', 'industry ' || n % 30, 'employees', n % 900, 'about', repeat(md5(n::text), 8)),
        1700000000000000, now() - interval '30 days'
      FROM generate_series(0, 4) AS type, generate_series(1, ${index === 0 ? size.groups : Math.ceil(size.groups / 4)}) AS n;`);
  }
  // Autovacuum does this on a server that has run for a while.
  await stack.sql("VACUUM ANALYZE persons, person_distinct_ids, groups;");

  await stack.analytics(`INSERT INTO persons (team_id, id, properties, is_identified, created_at, version, is_deleted)
    SELECT team_id, uuid, properties, is_identified, created_at, version, 0 FROM postgresql('{postgres}', 'analytics', 'persons', 'analytics', 'dev')`);
  await stack.analytics(`INSERT INTO groups (team_id, type_index, group_key, properties, created_at, version, is_deleted)
    SELECT team_id, type_index, group_key, properties, created_at, version, 0 FROM postgresql('{postgres}', 'analytics', 'groups', 'analytics', 'dev')`);
  await stack.analytics(`INSERT INTO person_overrides (team_id, distinct_id, person_id, version, is_deleted)
    SELECT ${team.id}, toString(${uuidOf("anonymous")}), ${uuidOf("person")}, 1700000000000000, 0
    FROM (SELECT 2 * (number + 1) AS n FROM numbers(${size.overrides}))`);
  const part = 1_000_000;
  for (let from = 0; from < size.events; from += part) {
    await stack.analytics(`INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, created_at, properties, elements_chain,
        person_id, person_created_at, person_properties, person_mode, group_0, session_id, historical_migration, version)
      SELECT ${team.id}, generateUUIDv7(number), ['$pageview', '$pageview', '$autocapture', '$pageleave', 'order placed', 'item added'][1 + number % 6],
        is_anonymous ? toString(${uuidOf("anonymous")}) : concat('user-', toString(n)),
        now64(6) - toIntervalSecond(cityHash64(number, 1) % 2592000) AS at, at,
        concat('{"$current_url":"https://shop.example.com/products/', toString(number % 700), '","$pathname":"/products/', toString(number % 700),
          '","$browser":"Chrome","$browser_version":143,"$os":"Windows","$device_type":"Desktop","$screen_width":1920,"$screen_height":1080,"$lib":"web","$lib_version":"1.467.5","$session_id":"', session,
          '","amount":', toString(number % 900), ',"$insert_id":"', hex(cityHash64(number, 3)), '"}'), '',
        is_anonymous AND n <= ${2 * size.overrides} ? ${uuidOf("before")} : ${uuidOf("person")},
        now64(3) - INTERVAL 40 DAY, '{"plan":"free"}', 'full', concat('group-', toString(1 + n % ${size.groups})),
        concat('0197c5a0-0000-7000-8000-', leftPad(toString(n), 12, '0')) AS session, false, toUnixTimestamp64Micro(at)
      FROM (SELECT number, 1 + toUInt64(pow(cityHash64(number) % 1000000007 / 1000000007, 2) * ${size.persons - 1}) AS n,
          n % 2 = 0 AND number % 3 = 0 AS is_anonymous FROM numbers(${from}, ${Math.min(part, size.events - from)}))
      SETTINGS max_partitions_per_insert_block = 0, max_threads = 3, max_block_size = 16384, min_insert_block_size_rows = 40000, min_insert_block_size_bytes = 20000000`);
  }
}
