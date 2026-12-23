//! Random HogQL that is valid, over all tables.

/// Small generator, so that a failure can be repeated from its seed.
pub struct Random(pub u64);

type Columns = Vec<(String, char)>;

impl Random {
    pub fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }

    /// `s` text, `n` number, `t` time, `u` uuid.
    fn table(&mut self) -> (&'static str, &'static [(&'static str, char)]) {
        const TABLES: [(&str, &[(&str, char)]); 9] = [
            (
                "events",
                &[
                    ("event", 's'),
                    ("distinct_id", 's'),
                    ("timestamp", 't'),
                    ("person_id", 'u'),
                    ("properties.a", 's'),
                    ("properties.n", 'n'),
                    ("person.properties.a", 's'),
                    ("person.id", 'u'),
                    ("group_0.properties.a", 's'),
                    ("$session_id", 's'),
                    ("properties", 's'),
                    ("session.$pageview_count", 'n'),
                    ("session.$start_timestamp", 't'),
                    ("uuid", 'u'),
                    ("$group_0", 's'),
                ],
            ),
            (
                "persons",
                &[
                    ("id", 'u'),
                    ("properties.a", 's'),
                    ("created_at", 't'),
                    ("properties", 's'),
                ],
            ),
            (
                "groups",
                &[("key", 's'), ("index", 'n'), ("properties.a", 's')],
            ),
            (
                "sessions",
                &[
                    ("session_id", 's'),
                    ("$pageview_count", 'n'),
                    ("$start_timestamp", 't'),
                    ("$entry_utm_source", 's'),
                ],
            ),
            ("cohort_people", &[("person_id", 'u'), ("cohort_id", 'n')]),
            (
                "session_replay_events",
                &[
                    ("session_id", 's'),
                    ("click_count", 'n'),
                    ("start_time", 't'),
                    ("first_url", 's'),
                ],
            ),
            (
                "raw_session_replay_events",
                &[
                    ("session_id", 's'),
                    ("person_id", 'u'),
                    ("person.properties.a", 's'),
                    ("min_first_timestamp", 't'),
                ],
            ),
            (
                "person_distinct_ids",
                &[("distinct_id", 's'), ("person_id", 'u')],
            ),
            (
                "raw_cohort_people",
                &[("person_id", 'u'), ("version", 'n'), ("sign", 'n')],
            ),
        ];
        // Events most of the time.
        TABLES[self.below(18).saturating_sub(9)]
    }

    fn of(&mut self, columns: &Columns, kind: char) -> Option<String> {
        let fit: Vec<_> = columns.iter().filter(|(_, other)| *other == kind).collect();
        (!fit.is_empty()).then(|| fit[self.below(fit.len())].0.clone())
    }

    fn value(&mut self, columns: &Columns, kind: char, depth: usize) -> String {
        let column = self.of(columns, kind);
        if let Some(column) = column.filter(|_| depth == 0 || !self.one_in(3)) {
            return column;
        }
        if depth == 0 || kind == 'u' {
            return match kind {
                's' => self.pick(&["'x'", "''", "'team_id'", "'it''s'"]).to_owned(),
                'n' => self.below(5).to_string(),
                't' => "toDateTime('2024-01-02 03:04:05')".to_owned(),
                _ => "toUUID('00000000-0000-0000-0000-000000000001')".to_owned(),
            };
        }
        let inner = |random: &mut Self, kind| random.value(columns, kind, depth - 1);
        match (kind, self.below(4)) {
            ('s', 0) => format!("concat({}, {})", inner(self, 's'), inner(self, 'n')),
            ('s', 1) => format!("upper({})", inner(self, 's')),
            ('s', 2) => format!(
                "if({}, {}, 'no')",
                self.condition(columns, 0),
                self.value(columns, 's', 0)
            ),
            ('s', _) => format!("toString({})", inner(self, 't')),
            ('n', 0) => format!("({} + {})", inner(self, 'n'), inner(self, 'n')),
            ('n', 1) => format!("length({})", inner(self, 's')),
            ('n', 2) => format!(
                "arraySum(arrayMap(team_id -> team_id * 2, [{}, 1]))",
                self.below(9)
            ),
            ('n', _) => format!("toHour({})", inner(self, 't')),
            (_, 0) => format!("toStartOfDay({})", inner(self, 't')),
            (_, 1) => format!("({} + INTERVAL 1 DAY)", inner(self, 't')),
            _ => format!("toStartOfHour({})", inner(self, 't')),
        }
    }

    fn condition(&mut self, columns: &Columns, depth: usize) -> String {
        if depth > 0 {
            match self.below(8) {
                0 => {
                    return format!(
                        "({} AND {})",
                        self.condition(columns, depth - 1),
                        self.condition(columns, depth - 1)
                    );
                }
                1 => {
                    return format!(
                        "({} OR {})",
                        self.condition(columns, depth - 1),
                        self.condition(columns, depth - 1)
                    );
                }
                2 => return format!("(NOT ({}))", self.condition(columns, depth - 1)),
                3 => {
                    if let Some(id) = self.of(columns, 'u') {
                        return format!("{id} {} COHORT 5", self.pick(&["IN", "NOT IN"]));
                    }
                }
                4 => {
                    let kind = ['s', 'u'][self.below(2)];
                    let (table, own) = self.table();
                    let own: Columns = own
                        .iter()
                        .map(|(name, kind)| ((*name).to_owned(), *kind))
                        .collect();
                    if let (Some(left), Some(right)) = (self.of(columns, kind), self.of(&own, kind))
                    {
                        let op = self.pick(&["IN", "NOT IN"]);
                        return format!("{left} {op} (SELECT {right} FROM {table})");
                    }
                }
                _ => {}
            }
        }
        let kind = ['s', 'n', 't'][self.below(3)];
        let (left, right) = (
            self.value(columns, kind, depth.min(1)),
            self.value(columns, kind, 0),
        );
        let op = match kind {
            's' => self.pick(&["=", "!=", "LIKE", "NOT ILIKE", "<"]),
            _ => self.pick(&["=", "!=", "<", ">="]),
        };
        format!("{left} {op} {right}")
    }

    /// A query, and its columns.
    fn select(&mut self, depth: usize) -> (String, Columns) {
        let mut columns = Columns::new();
        let mut from = String::new();
        let mut with = String::new();
        let sources = 1 + usize::from(self.one_in(3)) + usize::from(depth > 1 && self.one_in(5));
        let mut first_key = None;
        for index in 0..sources {
            let alias = format!("{}{depth}{index}", self.pick(&["t", "r", "c", "events_"]));
            let (source, own) = match depth > 0 && self.one_in(3) {
                true => {
                    let (query, own) = self.select(depth - 1);
                    if self.one_in(3) {
                        with.push_str(&format!(
                            "{}{alias}_w AS ({query})",
                            if with.is_empty() { "WITH " } else { ", " }
                        ));
                        (format!("{alias}_w"), own)
                    } else {
                        (format!("({query})"), own)
                    }
                }
                false => {
                    let (table, own) = self.table();
                    (
                        table.to_owned(),
                        own.iter()
                            .map(|(name, kind)| ((*name).to_owned(), *kind))
                            .collect(),
                    )
                }
            };
            let own: Columns = own
                .into_iter()
                .map(|(name, kind)| (format!("{alias}.{name}"), kind))
                .collect();
            let key = self
                .of(&own, 's')
                .or_else(|| self.of(&own, 'u'))
                .unwrap_or_else(|| own[0].0.clone());
            match &first_key {
                None => {
                    from = format!("{source} AS {alias}");
                    first_key = Some(key);
                }
                Some(first) => {
                    let kind = self.pick(&["JOIN", "LEFT JOIN", "LEFT ANY JOIN"]);
                    from.push_str(&format!(
                        " {kind} {source} AS {alias} ON toString({first}) = toString({key})"
                    ));
                }
            }
            columns.extend(own);
        }
        let mut out = Columns::new();
        let mut list = Vec::new();
        let grouped = self.one_in(2);
        for index in 0..1 + self.below(3) {
            let kind = ['s', 'n', 't', 'u'][self.below(4)];
            let name = format!("{}{index}", self.pick(&["a", "b", "team", "t"]));
            list.push(format!("{} AS {name}", self.value(&columns, kind, 2)));
            out.push((name, kind));
        }
        let keys: Vec<String> = (1..=list.len()).map(|n| n.to_string()).collect();
        if grouped {
            let argument = self.value(&columns, 's', 1);
            let number = self.value(&columns, 'n', 1);
            let aggregate = match self.below(5) {
                0 => "count()".to_owned(),
                1 => format!("uniqExact({argument})"),
                2 => format!("max(length({argument}))"),
                3 => format!("countIf({})", self.condition(&columns, 1)),
                _ => format!("round(sum({number}), 3)"),
            };
            list.push(format!("{aggregate} AS total"));
            out.push(("total".to_owned(), 'n'));
        }
        let distinct = if !grouped && self.one_in(5) {
            "DISTINCT "
        } else {
            ""
        };
        let mut query = format!("{with} SELECT {distinct}{} FROM {from}", list.join(", "));
        if self.one_in(2) {
            query.push_str(&format!(" WHERE {}", self.condition(&columns, 2)));
        }
        if grouped {
            query.push_str(&format!(" GROUP BY {}", keys.join(", ")));
        }
        (query.trim().to_owned(), out)
    }

    pub fn query(&mut self) -> String {
        let (query, columns) = self.select(2);
        if self.one_in(6) {
            return format!("SELECT * FROM ({query} UNION ALL {query}) AS u");
        }
        // Everything, so that nothing depends on which rows come first.
        let _ = columns;
        query
    }
}
