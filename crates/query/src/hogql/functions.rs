//! The functions a query may call. Everything else is refused, such as functions
//! that read files, dictionaries, settings or other servers, and those that can run for
//! minutes without looking at the time limit: edit distances, H3 cells, geometry and
//! bitmaps.

use std::collections::HashMap;
use std::sync::LazyLock;

use super::types::{Base, Type};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Scalar,
    Aggregate,
    /// Only with `OVER`.
    Window,
    /// The compiler writes something else than a call of this name.
    Special,
}

/// The type of a result.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Returns {
    /// This type; NULL if an argument is NULL.
    Type(Base),
    /// This type, and never NULL.
    Never(Base),
    /// This type or NULL.
    Maybe(Base),
    /// The type of the first argument.
    First,
    Unknown,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Function {
    pub name: &'static str,
    pub kind: Kind,
    pub min: usize,
    pub max: usize,
    pub returns: Returns,
    /// Texts in the first argument are read as numbers.
    pub numeric: bool,
}

use Returns::{First, Maybe, Never, Unknown};
const fn is(base: Base) -> Returns {
    Returns::Type(base)
}

/// `name:min-max`; no maximum in `name:1-`, and one number for both.
const SCALAR: &[(Returns, &str)] = &[
    (is(Base::String), "
        lower:1 upper:1 lowerUTF8:1 upperUTF8:1 left:2 right:2 substringUTF8:2-3 substring:2-3
        leftPad:2-3 rightPad:2-3 leftPadUTF8:2-3 rightPadUTF8:2-3 trimLeft:1 trimRight:1 trimBoth:1 trim:1
        format:2- reverseUTF8:1 repeat:2 replace:3 replaceAll:3 replaceOne:3 replaceRegexpAll:3
        replaceRegexpOne:3 translate:3 regexpQuoteMeta:1 extract:2 base64Encode:1 base64Decode:1
        tryBase64Decode:1 base58Encode:1 tryBase58Decode:1 hex:1 unhex:1 encodeXMLComponent:1
        decodeXMLComponent:1 extractTextFromHTML:1 appendTrailingCharIfAbsent:2 toValidUTF8:1 soundex:1
        punycodeEncode:1 punycodeDecode:1 normalizeUTF8NFC:1 initcap:1 char:1- substringIndex:3
        protocol:1 domain:1 domainWithoutWWW:1 topLevelDomain:1 firstSignificantSubdomain:1
        cutToFirstSignificantSubdomain:1 path:1 pathFull:1 queryString:1 fragment:1
        queryStringAndFragment:1 extractURLParameter:2 cutWWW:1 cutQueryString:1 cutFragment:1
        cutQueryStringAndFragment:1 cutURLParameter:2 decodeURLComponent:1 encodeURLComponent:1
        decodeURLFormComponent:1 encodeURLFormComponent:1 netloc:1
        arrayStringConcat:1-2 formatDateTime:2-3 dateName:2 concatWithSeparator:2- cutToFirstSignificantSubdomainWithWWW:1 regexpExtract:2-3
        base58Decode:1 IPv6NumToString:1 translateUTF8:3 monthName:1 timeZoneOf:1 toJSONString:1
        toTypeName:1 IPv4NumToString:1 cutIPv6:3 formatReadableSize:1 formatReadableQuantity:1
        formatReadableTimeDelta:1-2 formatReadableDecimalSize:1 bar:3-4
        JSONExtractString:1- JSONExtractRaw:1- JSON_VALUE:2 JSON_QUERY:2 JSONType:1- simpleJSONExtractString:2
        simpleJSONExtractRaw:2 
    "),
    (is(Base::Int), "
        length:1 lengthUTF8:1 position:2-3 positionUTF8:2-3
        locate:2-3 countSubstrings:2-3 
        port:1-2 multiMatchAnyIndex:2
        intExp2:1 intExp10:1
        rowNumberInBlock:0 bitHammingDistance:2 countMatches:2 countMatchesCaseInsensitive:2 multiSearchFirstPosition:2 multiSearchFirstIndex:2
        ascii:1 indexOf:2 arrayCount:1- countEqual:2 arrayUniq:1- arrayFirstIndex:2-
        arrayLastIndex:2- toYear:1-2 toQuarter:1-2 toMonth:1-2 toDayOfYear:1-2 toDayOfMonth:1-2 toDayOfWeek:1-3
        toHour:1-2 toMinute:1-2 toSecond:1-2 toUnixTimestamp:1-2 toUnixTimestamp64Milli:1
        toUnixTimestamp64Micro:1 toISOYear:1-2 toISOWeek:1-2 toWeek:1-3 toYearWeek:1-3 toYYYYMM:1-2
        toYYYYMMDD:1-2 toYYYYMMDDhhmmss:1-2 dateDiff:3-4 age:3 timeZoneOffset:1 toModifiedJulianDay:1
        cityHash64:1- sipHash64:1- xxHash64:1- murmurHash3_64:1- farmHash64:1- intDiv:2 intDivOrZero:2
        bitAnd:2 bitOr:2 bitXor:2 bitNot:1 bitShiftLeft:2 bitShiftRight:2 bitCount:1 bitTest:2
        JSONLength:1- JSONExtractInt:1- JSONExtractUInt:1- JSONArrayLength:1 sign:1 gcd:2 lcm:2
        IPv4StringToNum:1 roundAge:1 roundDuration:1 roundToExp2:1 rand:0 rand64:0 rowNumberInAllBlocks:0
        factorial:1 widthBucket:4 UUIDToNum:1
    "),
    (is(Base::Float), "
        exp:1 log:1 ln:1 exp2:1 log2:1 exp10:1 log10:1 log1p:1 sqrt:1 cbrt:1 erf:1 erfc:1 lgamma:1
        tgamma:1 sin:1 cos:1 tan:1 asin:1 acos:1 atan:1 atan2:2 hypot:2 sinh:1 cosh:1 asinh:1 acosh:1
        atanh:1 pow:2 power:2 degrees:1 radians:1 e:0 pi:0 divide:2 JSONExtractFloat:1-
        ngramDistanceUTF8:2 ngramSearchUTF8:2 ifNotFinite:2 L1Norm:1 LinfNorm:1 LinfDistance:2 max2:2 min2:2 ngramDistance:2 ngramDistanceCaseInsensitive:2 ngramSearch:2 ngramSearchCaseInsensitive:2
        randCanonical:0 arrayAUC:2
        arraySum:1-2 arrayAvg:1-2 arrayProduct:1 cosineDistance:2 L2Distance:2 L1Distance:2 dotProduct:2 
    "),
    (is(Base::Bool), "
        empty:1 notEmpty:1 startsWith:2 endsWith:2 match:2 multiMatchAny:2 multiSearchAny:2
        multiSearchAnyUTF8:2 hasToken:2
        mapExists:2 mapContainsKeyLike:2 hasSubsequenceUTF8:2 hasSubsequenceCaseInsensitiveUTF8:2
        hasSubsequence:2 hasSubsequenceCaseInsensitive:2 isValidUTF8:1
        has:2 hasAll:2 hasAny:2 hasSubstr:2 arrayExists:1- arrayAll:1- isValidJSON:1 JSONHas:1-
        JSONExtractBool:1- isIPv4String:1 isIPv6String:1 isIPAddressInRange:2 isNaN:1 isFinite:1
        isInfinite:1 xor:2- like:2 notLike:2 mapContains:2 
        simpleJSONHas:2 bitTestAll:2- bitTestAny:2-
    "),
    (is(Base::Array), "
        range:1-3 arrayConcat:1- arrayEnumerate:1 arrayEnumerateUniq:1- arrayEnumerateDense:1
        arrayPopBack:1 arrayPopFront:1 arrayPushBack:2 arrayPushFront:2 arrayResize:2-3 arraySlice:2-3
        arraySort:1- arrayReverseSort:1- arrayDifference:1 arrayDistinct:1 arrayIntersect:1-
        arrayUnion:1- arrayReverse:1 arrayFilter:2- arrayFlatten:1 arrayCompact:1 arrayZip:1- arrayMap:2-
        arrayFill:2- arraySplit:2- arrayReverseFill:2- arrayReverseSplit:2- arrayWithConstant:2
        arrayRotateLeft:2 arrayRotateRight:2 arrayShiftLeft:2-3 arrayShiftRight:2-3 arrayShuffle:1-2
        arrayPartialSort:2- arrayCumSum:1- arrayCumSumNonNegative:1- arrayRemove:2
        splitByChar:2-3 splitByString:2-3 splitByRegexp:2-3 splitByWhitespace:1-2 splitByNonAlpha:1-2
        alphaTokens:1-2 tokens:1 ngrams:2 extractAll:2 extractAllGroupsHorizontal:2 extractAllGroupsVertical:2
        extractGroups:2 multiSearchAllPositions:2 extractAllGroups:2 L1Normalize:1
        L2Normalize:1 multiMatchAllIndices:2 timeSlots:2-3
        URLHierarchy:1 URLPathHierarchy:1 extractURLParameters:1 extractURLParameterNames:1
        JSONExtractKeys:1- JSONExtractArrayRaw:1- JSONExtractKeysAndValuesRaw:1- mapKeys:1 mapValues:1
        emptyArrayString:0 emptyArrayInt64:0 emptyArrayFloat64:0
    "),
    (is(Base::Tuple), "tuple:0- "),
    (First, "
        abs:1 negate:1 round:1-2 floor:1-2 ceil:1-2 trunc:1-2 roundBankers:1-2 roundDown:2 plus:2 minus:2
        multiply:2 modulo:2 moduloOrZero:2 positiveModulo:2 reverse:1 materialize:1 identity:1
        greatest:1- least:1- addYears:2 addQuarters:2 addMonths:2 addWeeks:2 addDays:2 addHours:2 addMinutes:2
        addSeconds:2 subtractYears:2 subtractQuarters:2 subtractMonths:2 subtractWeeks:2 subtractDays:2
        subtractHours:2 subtractMinutes:2 subtractSeconds:2 toLastDayOfMonth:1-2
        indexHint:1
    "),
    (is(Base::Date), "
        toStartOfYear:1-2 toStartOfISOYear:1-2 toStartOfQuarter:1-2 toStartOfMonth:1-2 toMonday:1-2
        toLastDayOfWeek:1-2 makeDate:1-3 fromDaysSinceYearZero:1
    "),
    (is(Base::Time), "
        toStartOfDay:1-2 toStartOfHour:1-2 toStartOfMinute:1-2 toStartOfSecond:1-2 toStartOfFiveMinutes:1-2
        toStartOfTenMinutes:1-2 toStartOfFifteenMinutes:1-2 timeSlot:1-2 fromUnixTimestamp64Milli:1
        UUIDv7ToDateTime:1
    "),
    (is(Base::Interval), "
        toIntervalMillisecond:1 toIntervalSecond:1 toIntervalMinute:1 toIntervalHour:1 toIntervalDay:1 toIntervalWeek:1
        toIntervalMonth:1 toIntervalQuarter:1 toIntervalYear:1
    "),
    (Unknown, "
        arrayElement:2 arrayJoin:1 arrayFirst:2- arrayLast:2- arrayMin:1-2 arrayMax:1-2
        arrayFold:3- arrayElementOrNull:2 tupleElement:2-3 map:0- mapFromArrays:2
        mapFilter:2 mapApply:2 mapAdd:2- mapSubtract:2- mapExtractKeyLike:2 mapPopulateSeries:1-3 tupleMultiply:2 tupleDivide:2 tupleNegate:1
        IPv4CIDRToRange:2 IPv4ToIPv6:1 toIPv4OrZero:1 toIPv6OrZero:1 mapUpdate:2 toLowCardinality:1
        dateTrunc:2-3 toStartOfInterval:2-4 finalizeAggregation:1 
        
        toIPv4:1 toIPv6:1 transform:3-4 
        MD5:1 SHA1:1 SHA224:1 SHA256:1 SHA512:1 sipHash128:1- generateUUIDv4:0 tupleToNameValuePairs:1
        L2Norm:1 tuplePlus:2 tupleMinus:2 tupleMultiplyByNumber:2 tupleDivideByNumber:2
    "),
];

/// The compiler handles these by name.
const SPECIAL: &[(Returns, &str)] = &[
    (
        is(Base::Int),
        "positionCaseInsensitive:2-3 positionCaseInsensitiveUTF8:2-3
        countSubstringsCaseInsensitive:2-3 countSubstringsCaseInsensitiveUTF8:2-3
        multiSearchFirstPositionCaseInsensitive:2 multiSearchFirstIndexCaseInsensitive:2",
    ),
    (
        is(Base::Bool),
        "multiSearchAnyCaseInsensitive:2 multiSearchAnyCaseInsensitiveUTF8:2
        hasTokenCaseInsensitive:2 ilike:2 notILike:2",
    ),
    (is(Base::Array), "multiSearchAllPositionsCaseInsensitive:2"),
    (Maybe(Base::Int), "toInt:1 toIntOrZero:1 toIntOrDefault:1-2"),
    (
        Maybe(Base::Float),
        "toFloat:1 toFloatOrZero:1 toFloatOrDefault:1-2",
    ),
    (Maybe(Base::Bool), "toBool:1"),
    (Maybe(Base::Uuid), "toUUID:1"),
    (Maybe(Base::Date), "toDate:1 today:0 yesterday:0"),
    (
        Maybe(Base::Time),
        "toDateTime:1-2 toDateTime64:1-3 now:0-1 now64:0-2 parseDateTime:2-3
        parseDateTimeBestEffort:1-2 fromUnixTimestamp:1 toTimeZone:2 toStartOfWeek:1-3",
    ),
    (
        is(Base::String),
        "toString:1 concat:1- toDecimal:2 sha1Hex:1 md5Hex:1 sha256Hex:1 split_part:3",
    ),
    (
        Never(Base::Bool),
        "isNull:1 isNotNull:1 not:1 and:0- or:0- equals:2 notEquals:2 less:2 lessOrEquals:2
        greater:2 greaterOrEquals:2 in:2 notIn:2",
    ),
    (
        Unknown,
        "if:3 multiIf:3- ifNull:2 nullIf:2 coalesce:1- assumeNotNull:1 toNullable:1 JSONExtract:2-
        arrayReduce:2- accurateCast:2 accurateCastOrNull:2 sortableSemver:1 array:0-
        dateAdd:2-3 dateSub:2-3 date_part:2",
    ),
];

const AGGREGATE: &[(Returns, &str)] = &[
    (Never(Base::Int), "count:0-1 uniq:1- uniqExact:1- uniqCombined:1- uniqCombined64:1- uniqHLL12:1-
        uniqTheta:1- uniqUpTo:1- windowFunnel:2- sequenceCount:2-"),
    (Never(Base::Bool), "sequenceMatch:2-"),
    (Never(Base::Array), "groupArray:1 groupArrayLast:1 groupUniqArray:1 groupArraySample:1 topK:1
        topKWeighted:2 groupArraySorted:1 retention:1- quantiles:1 quantilesExact:1 quantilesTDigest:1
        quantilesTiming:1 histogram:1 groupArrayInsertAt:2 groupArrayMovingAvg:1 groupArrayMovingSum:1
        groupConcat:1 sequenceMatchEvents:2- "),
    (is(Base::Float), "avg:1 avgWeighted:2 median:1 medianExact:1 medianExactLow:1 medianExactHigh:1 medianTiming:1 medianExactWeighted:2
        cramersV:2 cramersVBiasCorrected:2 theilsU:2 contingency:2 medianTDigest:1 quantile:1 quantileExact:1
        quantileExactLow:1 quantileExactHigh:1 quantileExactInclusive:1 quantileExactExclusive:1
        quantileTDigest:1 quantileTiming:1 quantileExactWeighted:2 quantileTDigestWeighted:2
        stddevPop:1 stddevSamp:1 varPop:1 varSamp:1 covarPop:2 covarSamp:2 corr:2 skewPop:1 skewSamp:1
        kurtPop:1 kurtSamp:1 entropy:1- simpleLinearRegression:2 exponentialMovingAverage:2"),
    (First, "min:1 max:1 sum:1 sumWithOverflow:1 any:1 anyLast:1 anyHeavy:1 argMin:2 argMax:2 deltaSum:1
        first_value:1 last_value:1 singleValueOrNull:1"),
    (Unknown, "deltaSumTimestamp:2 sumMappedArrays:2 minMappedArrays:2 maxMappedArrays:2 groupBitAnd:1 groupBitOr:1
        groupBitXor:1 boundingRatio:2 maxIntersections:2 maxIntersectionsPosition:2 mannWhitneyUTest:2
        studentTTest:2 welchTTest:2"),
];

const WINDOW: &[(Returns, &str)] = &[
    (Never(Base::Int), "row_number:0 rank:0 dense_rank:0 ntile:1"),
    (Never(Base::Float), "percent_rank:0 cume_dist:0"),
    (
        Unknown,
        "lagInFrame:1-3 leadInFrame:1-3 lag:1-3 lead:1-3 nth_value:2",
    ),
];

/// Functions whose first argument is a number, so that `sum(properties.price)`
/// works though properties are text.
const NUMERIC: &str = " sum avg median quantile quantiles quantileExact quantileTDigest quantileTiming \
    stddevPop stddevSamp varPop varSamp round floor ceil trunc abs sqrt log log10 log2 exp pow power sign \
    negate roundBankers sumWithOverflow medianExact histogram quantilesExact plus minus multiply divide \
    intDiv modulo ";

/// Functions that take a time zone last, and at which place, from 0.
const ZONED: &[(usize, &str)] = &[
    (
        1,
        " toYear toQuarter toMonth toDayOfYear toDayOfMonth toHour toMinute toSecond toISOYear \
         toISOWeek toYYYYMM toYYYYMMDD toYYYYMMDDhhmmss toLastDayOfMonth toStartOfYear \
         toStartOfISOYear toStartOfQuarter toStartOfMonth toMonday toStartOfDay toStartOfHour \
         toStartOfMinute toStartOfSecond toStartOfFiveMinutes toStartOfTenMinutes \
         toStartOfFifteenMinutes timeSlot now64 toDateTime toTimeZone parseDateTimeBestEffort ",
    ),
    (0, " now "),
    (
        2,
        " toDateTime64 parseDateTime toDayOfWeek toWeek toYearWeek toStartOfWeek formatDateTime dateTrunc ",
    ),
];

/// Where the function takes a time zone.
pub(crate) fn zone_position(name: &str) -> Option<usize> {
    let has = |list: &str| list.contains(&format!(" {name} "));
    ZONED.iter().find(|(_, list)| has(list)).map(|(at, _)| *at)
}

/// PostHog has these, and we do not yet.
const LATER: [&str; 4] = [
    "matchesAction",
    "matchesInsight",
    "convertCurrency",
    "sparkline",
];

pub(crate) fn comes_later(name: &str) -> bool {
    LATER.contains(&name)
}

/// Endings of aggregate functions and how they change the number of arguments.
pub(crate) const COMBINATORS: [(&str, usize); 9] = [
    ("If", 1),
    ("Array", 0),
    ("ForEach", 0),
    ("OrNull", 0),
    ("OrDefault", 0),
    ("Distinct", 0),
    ("State", 0),
    ("Merge", 0),
    ("Map", 0),
];

/// Other names, as in SQL, PostHog or older versions.
const ALIASES: &[(&str, &str)] = &[
    ("ceiling", "ceil"),
    ("truncate", "trunc"),
    ("substr", "substring"),
    ("mid", "substring"),
    ("lcase", "lower"),
    ("ucase", "upper"),
    ("mod", "modulo"),
    ("ltrim", "trimLeft"),
    ("rtrim", "trimRight"),
    ("rand32", "rand"),
    ("lpad", "leftPad"),
    ("rpad", "rightPad"),
    ("char_length", "lengthUTF8"),
    ("character_length", "lengthUTF8"),
    ("date_trunc", "dateTrunc"),
    ("date_diff", "dateDiff"),
    ("date_add", "dateAdd"),
    ("date_sub", "dateSub"),
    ("year", "toYear"),
    ("quarter", "toQuarter"),
    ("month", "toMonth"),
    ("day", "toDayOfMonth"),
    ("hour", "toHour"),
    ("minute", "toMinute"),
    ("second", "toSecond"),
    ("countDistinct", "uniqExact"),
    ("countDistinctIf", "uniqExactIf"),
    ("toFloatOrNull", "toFloat"),
    ("toFloat64", "toFloat"),
    ("toFloat64OrNull", "toFloat"),
    ("toFloat64OrZero", "toFloatOrZero"),
    ("toIntOrNull", "toInt"),
    ("toInt64", "toInt"),
    ("toInt64OrNull", "toInt"),
    ("toInt64OrZero", "toIntOrZero"),
    ("toDateOrNull", "toDate"),
    ("_toDate", "toDate"),
    ("_toInt64", "toInt"),
    ("toDateTimeOrNull", "toDateTime"),
    ("parseDateTime64BestEffort", "parseDateTimeBestEffort"),
    ("parseDateTime64BestEffortOrNull", "parseDateTimeBestEffort"),
    ("parseDateTimeBestEffortOrNull", "parseDateTimeBestEffort"),
    ("current_timestamp", "now"),
    ("array_agg", "groupArray"),
    ("string_agg", "groupConcat"),
    ("stddev", "stddevSamp"),
    ("variance", "varSamp"),
    ("any_value", "any"),
    ("first", "any"),
    ("lastValue", "last_value"),
    ("firstValue", "first_value"),
    ("sha1", "sha1Hex"),
    ("SHA256Hex", "sha256Hex"),
    ("timezone", "toTimeZone"),
    ("date_subtract", "dateSub"),
    ("timeStampAdd", "dateAdd"),
    ("timeStampSub", "dateSub"),
    ("to_timestamp", "fromUnixTimestamp"),
    ("concat_ws", "concatWithSeparator"),
    ("every", "min"),
    ("make_date", "makeDate"),
    ("width_bucket", "widthBucket"),
    ("splitPart", "split_part"),
    ("arrayReverseSorted", "arrayReverseSort"),
];

static FUNCTIONS: LazyLock<HashMap<&str, Function>> = LazyLock::new(|| {
    let mut functions = HashMap::new();
    let groups = [
        (Kind::Scalar, SCALAR),
        (Kind::Special, SPECIAL),
        (Kind::Aggregate, AGGREGATE),
        (Kind::Window, WINDOW),
    ];
    for (kind, group) in groups {
        for &(returns, list) in group {
            for entry in list.split_whitespace() {
                let (name, count) = entry.split_once(':').unwrap_or((entry, "0"));
                let (min, max) = count.split_once('-').unwrap_or((count, count));
                let function = Function {
                    name,
                    kind,
                    min: min.parse().unwrap_or(0),
                    max: max.parse().unwrap_or(usize::MAX),
                    returns,
                    numeric: NUMERIC.contains(&format!(" {name} ")),
                };
                functions.insert(name, function);
            }
        }
    }
    functions
});

/// Without capitals, for `COUNT` and `todate`.
static LOWER: LazyLock<HashMap<String, &str>> = LazyLock::new(|| {
    let names = FUNCTIONS.keys().map(|name| (name.to_lowercase(), *name));
    let aliases = ALIASES.iter().map(|(name, to)| (name.to_lowercase(), *to));
    aliases.chain(names).collect()
});

/// The function and its combinators, or `None` if it is not allowed.
pub(crate) fn find(name: &str) -> Option<(Function, Vec<&'static str>)> {
    // Aliases can have combinators themselves, so they are only looked up whole.
    let plain = |name: &str| {
        let known = FUNCTIONS.get(name).copied();
        known.or_else(|| FUNCTIONS.get(*LOWER.get(&name.to_lowercase())?).copied())
    };
    if let Some(function) = plain(name) {
        return Some((function, vec![]));
    }
    let alias = ALIASES.iter().find(|(alias, _)| *alias == name);
    let mut rest = alias.map_or(name, |(_, to)| to);
    let mut combinators = Vec::new();
    while combinators.len() < 4 {
        let mut all = COMBINATORS.into_iter();
        let (ending, _) = all.find(|(ending, _)| rest.ends_with(ending))?;
        rest = &rest[..rest.len() - ending.len()];
        combinators.insert(0, ending);
        if let Some(function) = plain(rest).filter(|found| found.kind == Kind::Aggregate) {
            return Some((function, combinators));
        }
    }
    None
}

/// All names, for the editor and for suggestions.
pub(crate) fn names() -> impl Iterator<Item = &'static str> {
    FUNCTIONS.keys().copied()
}

/// `sum`, `countIf`, but not `lower`.
pub(crate) fn is_aggregate(name: &str) -> bool {
    find(name).is_some_and(|(function, _)| function.kind == Kind::Aggregate)
}

/// Functions that ClickHouse must have, since they are called by their name.
pub fn native_functions() -> impl Iterator<Item = &'static str> {
    let native = FUNCTIONS.values().filter(|f| f.kind != Kind::Special);
    native.map(|function| function.name)
}

pub(crate) fn get(name: &str) -> Option<Function> {
    FUNCTIONS.get(name).copied()
}

impl Returns {
    /// The type of a result for these arguments.
    pub(crate) fn resolve(self, args: &[Type]) -> Type {
        let nullable = args.iter().any(|arg| arg.nullable);
        match self {
            Self::Type(base) => Type { base, nullable },
            Never(base) => Type::new(base),
            Maybe(base) => Type::nullable(base),
            First => args.first().map_or(Type::UNKNOWN, |first| Type {
                base: first.base,
                nullable,
            }),
            Unknown => Type::UNKNOWN,
        }
    }
}

/// Types that `accurateCast` and `JSONExtract` accept, written as ClickHouse does. `None`
/// for all others: those that are only for storage, such as states of aggregate
/// functions, or that can hold anything, such as `Dynamic` and `JSON`.
pub(crate) fn type_name(text: &str) -> Option<String> {
    let mut reader = TypeReader { rest: text.trim() };
    let short = text.len() < 1000;
    let name = short.then(|| reader.one(0)).flatten()?;
    reader.rest.is_empty().then_some(name)
}

struct TypeReader<'a> {
    rest: &'a str,
}

impl<'a> TypeReader<'a> {
    fn word(&mut self) -> &'a str {
        let end = |c: char| !c.is_ascii_alphanumeric() && c != '_';
        let (word, rest) = self
            .rest
            .split_at(self.rest.find(end).unwrap_or(self.rest.len()));
        self.rest = rest.trim_start();
        word
    }

    fn symbol(&mut self, symbol: char) -> Option<()> {
        self.rest = self.rest.strip_prefix(symbol)?.trim_start();
        Some(())
    }

    /// `(item, item)`
    fn list(&mut self, mut item: impl FnMut(&mut Self) -> Option<String>) -> Option<Vec<String>> {
        self.symbol('(')?;
        let mut items = vec![item(self)?];
        while self.symbol(',').is_some() {
            items.push(item(self)?);
        }
        self.symbol(')')?;
        Some(items)
    }

    fn one(&mut self, depth: usize) -> Option<String> {
        if depth > 20 {
            return None;
        }
        let name = self.word();
        let inner = |reader: &mut Self| reader.one(depth + 1);
        let number = |reader: &mut Self| {
            let number = reader.word().parse::<u8>().ok()?;
            Some(number.to_string())
        };
        let (items, wanted) = match name {
            "String" | "Bool" | "UUID" | "IPv4" | "IPv6" | "Date" | "Date32" | "DateTime"
            | "Int8" | "Int16" | "Int32" | "Int64" | "Int128" | "Int256" | "UInt8" | "UInt16"
            | "UInt32" | "UInt64" | "UInt128" | "UInt256" | "Float32" | "Float64" => {
                return Some(name.to_owned());
            }
            "DateTime64" if !self.rest.starts_with('(') => return Some(name.to_owned()),
            "Array" | "Nullable" | "LowCardinality" => (self.list(inner)?, 1..=1),
            "Map" => (self.list(inner)?, 2..=2),
            "Tuple" => {
                let item = |reader: &mut Self| {
                    // `Tuple(a String)`: a name, if a type follows.
                    let before = reader.rest;
                    let name = reader.word();
                    let named = reader.rest.starts_with(|c: char| c.is_ascii_alphabetic());
                    let good = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
                    match named && good {
                        true => Some(format!("{name} {}", inner(reader)?)),
                        false => {
                            reader.rest = before;
                            inner(reader)
                        }
                    }
                };
                (self.list(item)?, 1..=100)
            }
            "DateTime64" | "FixedString" => (self.list(number)?, 1..=1),
            "Decimal" => (self.list(number)?, 1..=2),
            _ => return None,
        };
        let fits = wanted.contains(&items.len());
        fits.then(|| format!("{name}({})", items.join(", ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_names_and_combinators() {
        let name = |text| find(text).map(|(function, endings)| (function.name, endings));
        assert_eq!(name("COUNT"), Some(("count", vec![])));
        assert_eq!(name("todatetime"), Some(("toDateTime", vec![])));
        assert_eq!(name("sumIf"), Some(("sum", vec!["If"])));
        assert_eq!(name("countDistinctIf"), Some(("uniqExact", vec!["If"])));
        assert_eq!(
            name("groupArrayArrayIf"),
            Some(("groupArray", vec!["Array", "If"]))
        );
        assert_eq!(name("uniqStateIfIfIfIfIf"), None);
        assert_eq!(name("lowerIf"), None);
    }

    /// A function that is new here must be new in the file too, so that someone looks at
    /// it. `UPDATE_GOLDEN=1` writes the file.
    #[test]
    fn exactly_these_are_allowed() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/functions.txt");
        let mut all: Vec<String> = names().map(str::to_owned).collect();
        all.extend(ALIASES.iter().map(|(name, to)| format!("{name} = {to}")));
        all.extend(COMBINATORS.iter().map(|(name, _)| format!("*{name}")));
        all.sort();
        let all = all.join("\n") + "\n";
        if std::env::var_os("UPDATE_GOLDEN").is_some() {
            std::fs::write(path, &all).unwrap();
        }
        let known = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        assert!(all == known, "the list has changed:\n{all}");
    }

    #[test]
    fn unsafe_functions_are_unknown() {
        for name in [
            "file",
            "url",
            "s3",
            "remote",
            "dictGet",
            "dictGetOrDefault",
            "joinGet",
            "getSetting",
            "getMacro",
            "hostName",
            "currentUser",
            "currentDatabase",
            "version",
            "uptime",
            "sleep",
            "sleepEachRow",
            "throwIf",
            "evalMLMethod",
            "catboostEvaluate",
            "addressToLine",
            "demangle",
            "getOSKernelVersion",
            "serverUUID",
            "tcpPort",
            "displayName",
            "query_id",
            "currentQueryID",
            "filesystemAvailable",
            "zookeeperSessionUptime",
            "transactionID",
            "mergeTreeIndex",
            "initializeAggregation",
            "lowCardinalityIndices",
            "blockSerializedSize",
            "getServerSetting",
            "reinterpret",
            "nothing",
            "aiGenerateContent",
            "executable",
            "h3kRing",
            "levenshteinDistance",
            "bitmapBuild",
            "neighbor",
            "runningDifference",
            "encrypt",
            "decrypt",
        ] {
            assert!(find(name).is_none(), "{name}");
        }
    }

    #[test]
    fn types() {
        for (text, expected) in [
            ("String", "String"),
            (" Nullable( Float64 ) ", "Nullable(Float64)"),
            (
                "Array(Tuple(a String,b Int64))",
                "Array(Tuple(a String, b Int64))",
            ),
            ("Tuple(String, Array(UInt8))", "Tuple(String, Array(UInt8))"),
            (
                "Tuple(AggregateFunction String)",
                "Tuple(AggregateFunction String)",
            ),
            ("Map(String, String)", "Map(String, String)"),
            ("Decimal(18, 2)", "Decimal(18, 2)"),
            ("DateTime64(6)", "DateTime64(6)"),
        ] {
            assert_eq!(type_name(text).as_deref(), Some(expected), "{text}");
        }
        for text in [
            "",
            "Strin",
            "string",
            "AggregateFunction(sum, Int64)",
            "Array(AggregateFunction (sum , UInt64 ))",
            "Tuple(a AggregateFunction(sum, UInt64))",
            "Tuple(a AggregateFunction (sum , UInt64 ))",
            "Array(a String)",
            "Nullable(a Int8)",
            "Map(a String, String)",
            "SimpleAggregateFunction(sum, UInt64)",
            "Array(String",
            "Array(String))",
            "Array()",
            "Tuple()",
            "Map(String)",
            "String(5)",
            "Int8 String",
            "String'",
            "a String",
            "Object('json')",
            "Dynamic",
            "JSON",
            "Array(JSON)",
            "Variant(String, Int8)",
            "Nested(a String)",
            "Enum8('a' = 1)",
            "FixedString(100000)",
        ] {
            assert_eq!(type_name(text), None, "{text}");
        }
        assert_eq!(
            type_name(&format!("{}Int8{}", "Array(".repeat(30), ")".repeat(30))),
            None
        );
    }
}
