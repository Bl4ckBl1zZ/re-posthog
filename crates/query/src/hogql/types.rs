//! What the compiler knows about the type of an expression.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Base {
    Unknown,
    Bool,
    Int,
    Float,
    String,
    /// JSON text of an object, such as `properties`.
    Json,
    Uuid,
    Date,
    /// In UTC. Must be put in the team's time zone before a function sees it.
    UtcTime,
    /// In the team's time zone.
    Time,
    Interval,
    Array,
    Tuple,
    /// Unfinished aggregation, as from `uniqState`.
    State,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Type {
    pub base: Base,
    pub nullable: bool,
}

impl Type {
    pub(crate) const UNKNOWN: Self = Self {
        base: Base::Unknown,
        nullable: true,
    };

    pub(crate) const fn new(base: Base) -> Self {
        let nullable = false;
        Self { base, nullable }
    }

    pub(crate) const fn nullable(base: Base) -> Self {
        let nullable = true;
        Self { base, nullable }
    }

    pub(crate) fn is_number(self) -> bool {
        matches!(self.base, Base::Int | Base::Float)
    }

    pub(crate) fn is_time(self) -> bool {
        matches!(self.base, Base::UtcTime | Base::Time)
    }

    /// For people.
    pub(crate) fn name(self) -> &'static str {
        match self.base {
            Base::Unknown => "any",
            Base::Bool => "Bool",
            Base::Int => "Int",
            Base::Float => "Float",
            Base::String => "String",
            Base::Json => "JSON",
            Base::Uuid => "UUID",
            Base::Date => "Date",
            Base::UtcTime | Base::Time => "DateTime",
            Base::Interval => "Interval",
            Base::Array => "Array",
            Base::Tuple => "Tuple",
            Base::State => "AggregateFunction",
        }
    }
}
