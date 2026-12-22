//! The functions a query may call. Everything else is refused, such as functions
//! that read files, dictionaries, settings or other servers.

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
        arrayStringConcat:1-2 formatDateTime:2-3 dateName:2 monthName:1 timeZoneOf:1 toJSONString:1
        toTypeName:1 IPv4NumToString:1 cutIPv6:3 formatReadableSize:1 formatReadableQuantity:1
        formatReadableTimeDelta:1-2 formatReadableDecimalSize:1 bar:3-4
        JSONExtractString:1- JSONExtractRaw:1- JSON_VALUE:2 JSON_QUERY:2 JSONType:1- simpleJSONExtractString:2
        simpleJSONExtractRaw:2 stringJaccardIndexUTF8:2
    "),
    (is(Base::Int), "
        length:1 lengthUTF8:1 position:2-3 positionCaseInsensitive:2-3 positionUTF8:2-3
        positionCaseInsensitiveUTF8:2-3 locate:2-3 countSubstrings:2-3 countSubstringsCaseInsensitive:2-3
        countMatches:2 countMatchesCaseInsensitive:2 multiSearchFirstPosition:2 multiSearchFirstIndex:2
        ascii:1 levenshteinDistance:2 damerauLevenshteinDistance:2 indexOf:2 arrayCount:1- countEqual:2 arrayUniq:1- arrayFirstIndex:2-
        arrayLastIndex:2- toYear:1 toQuarter:1 toMonth:1 toDayOfYear:1 toDayOfMonth:1 toDayOfWeek:1-2
        toHour:1 toMinute:1 toSecond:1 toUnixTimestamp:1-2 toUnixTimestamp64Milli:1
        toUnixTimestamp64Micro:1 toISOYear:1 toISOWeek:1 toWeek:1-2 toYearWeek:1-2 toYYYYMM:1
        toYYYYMMDD:1 toYYYYMMDDhhmmss:1 dateDiff:3-4 age:3 timeZoneOffset:1 toModifiedJulianDay:1
        cityHash64:1- sipHash64:1- xxHash64:1- murmurHash3_64:1- farmHash64:1- intDiv:2 intDivOrZero:2
        bitAnd:2 bitOr:2 bitXor:2 bitNot:1 bitShiftLeft:2 bitShiftRight:2 bitCount:1 bitTest:2
        JSONLength:1- JSONExtractInt:1- JSONExtractUInt:1- JSONArrayLength:1 sign:1 gcd:2 lcm:2
        IPv4StringToNum:1 roundAge:1 roundDuration:1 roundToExp2:1 rand:0 rand64:0 rowNumberInAllBlocks:0
        geoToH3:3 h3GetResolution:1 factorial:1 widthBucket:4 UUIDToNum:1
    "),
    (is(Base::Float), "
        exp:1 log:1 ln:1 exp2:1 log2:1 exp10:1 log10:1 log1p:1 sqrt:1 cbrt:1 erf:1 erfc:1 lgamma:1
        tgamma:1 sin:1 cos:1 tan:1 asin:1 acos:1 atan:1 atan2:2 hypot:2 sinh:1 cosh:1 asinh:1 acosh:1
        atanh:1 pow:2 power:2 degrees:1 radians:1 e:0 pi:0 divide:2 JSONExtractFloat:1-
        ngramDistance:2 ngramDistanceCaseInsensitive:2 ngramSearch:2 ngramSearchCaseInsensitive:2
        greatCircleDistance:4 geoDistance:4 greatCircleAngle:4 randCanonical:0 arrayAUC:2
        cosineDistance:2 L2Distance:2 L1Distance:2 dotProduct:2 jaroSimilarity:2 jaroWinklerSimilarity:2 byteHammingDistance:2
    "),
    (is(Base::Bool), "
        empty:1 notEmpty:1 startsWith:2 endsWith:2 match:2 multiMatchAny:2 multiSearchAny:2
        multiSearchAnyUTF8:2 multiSearchAnyCaseInsensitive:2 multiSearchAnyCaseInsensitiveUTF8:2 hasToken:2
        hasTokenCaseInsensitive:2 hasSubsequence:2 hasSubsequenceCaseInsensitive:2 isValidUTF8:1
        has:2 hasAll:2 hasAny:2 hasSubstr:2 arrayExists:1- arrayAll:1- isValidJSON:1 JSONHas:1-
        JSONExtractBool:1- isIPv4String:1 isIPv6String:1 isIPAddressInRange:2 isNaN:1 isFinite:1
        isInfinite:1 xor:2- like:2 ilike:2 notLike:2 notILike:2 mapContains:2 pointInPolygon:2-
        pointInEllipses:6- simpleJSONHas:2 bitTestAll:2- bitTestAny:2-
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
        extractGroups:2 multiSearchAllPositions:2 multiMatchAllIndices:2 timeSlots:2-3
        URLHierarchy:1 URLPathHierarchy:1 extractURLParameters:1 extractURLParameterNames:1
        JSONExtractKeys:1- JSONExtractArrayRaw:1- JSONExtractKeysAndValuesRaw:1- mapKeys:1 mapValues:1
        bitmapToArray:1 h3kRing:2 emptyArrayString:0 emptyArrayInt64:0 emptyArrayFloat64:0
    "),
    (is(Base::Tuple), "tuple:0- geohashDecode:1 h3ToGeo:1"),
    (First, "
        abs:1 negate:1 round:1-2 floor:1-2 ceil:1-2 trunc:1-2 roundBankers:1-2 roundDown:2 plus:2 minus:2
        multiply:2 modulo:2 moduloOrZero:2 positiveModulo:2 reverse:1 materialize:1 identity:1
        greatest:1- least:1- addYears:2 addQuarters:2 addMonths:2 addWeeks:2 addDays:2 addHours:2 addMinutes:2
        addSeconds:2 subtractYears:2 subtractQuarters:2 subtractMonths:2 subtractWeeks:2 subtractDays:2
        subtractHours:2 subtractMinutes:2 subtractSeconds:2 toLastDayOfMonth:1
        indexHint:1
    "),
    (is(Base::Date), "
        toStartOfYear:1 toStartOfISOYear:1 toStartOfQuarter:1 toStartOfMonth:1 toMonday:1
        toLastDayOfWeek:1-2 makeDate:1-3 fromDaysSinceYearZero:1
    "),
    (is(Base::Time), "
        toStartOfDay:1 toStartOfHour:1 toStartOfMinute:1 toStartOfSecond:1 toStartOfFiveMinutes:1
        toStartOfTenMinutes:1 toStartOfFifteenMinutes:1 timeSlot:1 fromUnixTimestamp64Milli:1
        UUIDv7ToDateTime:1
    "),
    (is(Base::Interval), "
        toIntervalSecond:1 toIntervalMinute:1 toIntervalHour:1 toIntervalDay:1 toIntervalWeek:1
        toIntervalMonth:1 toIntervalQuarter:1 toIntervalYear:1
    "),
    (Unknown, "
        arrayElement:2 arrayJoin:1 arrayFirst:2- arrayLast:2- arrayMin:1-2 arrayMax:1-2 arraySum:1-2
        arrayAvg:1-2 arrayProduct:1 arrayFold:3- arrayElementOrNull:2 tupleElement:2-3 map:0- mapFromArrays:2
        mapFilter:2 mapApply:2 mapAdd:2- mapSubtract:2- mapUpdate:2 toLowCardinality:1
        dateTrunc:2-3 toStartOfInterval:2-4 finalizeAggregation:1 bitmapBuild:1 bitmapCardinality:1
        bitmapAnd:2 bitmapOr:2 bitmapAndCardinality:2 bitmapOrCardinality:2 bitmapContains:2 runningDifference:1
        toIPv4:1 toIPv6:1 neighbor:2-3 transform:3-4 geohashEncode:2-3
        MD5:1 SHA1:1 SHA224:1 SHA256:1 SHA512:1 sipHash128:1- generateUUIDv4:0 tupleToNameValuePairs:1
        L2Norm:1 tuplePlus:2 tupleMinus:2 tupleMultiplyByNumber:2 tupleDivideByNumber:2
    "),
];

/// The compiler handles these by name.
const SPECIAL: &[(Returns, &str)] = &[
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
        parseDateTimeBestEffort:1-2 fromUnixTimestamp:1 toTimeZone:2 toStartOfWeek:1-2",
    ),
    (
        is(Base::String),
        "toString:1 concat:1- toDecimal:2 sha1Hex:1 md5Hex:1 sha256Hex:1",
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
        dateAdd:2-3 dateSub:2-3",
    ),
];

const AGGREGATE: &[(Returns, &str)] = &[
    (Never(Base::Int), "count:0-1 uniq:1- uniqExact:1- uniqCombined:1- uniqCombined64:1- uniqHLL12:1-
        uniqTheta:1- uniqUpTo:1- groupBitmap:1 windowFunnel:2- sequenceCount:2-"),
    (Never(Base::Bool), "sequenceMatch:2-"),
    (Never(Base::Array), "groupArray:1 groupArrayLast:1 groupUniqArray:1 groupArraySample:1 topK:1
        topKWeighted:2 groupArraySorted:1 retention:1- quantiles:1 quantilesExact:1 quantilesTDigest:1
        quantilesTiming:1 histogram:1 groupArrayInsertAt:2 groupArrayMovingAvg:1 groupArrayMovingSum:1
        groupConcat:1 sequenceMatchEvents:2- groupArrayIntersect:1"),
    (is(Base::Float), "avg:1 avgWeighted:2 median:1 medianExact:1 medianTDigest:1 quantile:1 quantileExact:1
        quantileExactLow:1 quantileExactHigh:1 quantileExactInclusive:1 quantileExactExclusive:1
        quantileTDigest:1 quantileTiming:1 quantileExactWeighted:2 quantileTDigestWeighted:2
        stddevPop:1 stddevSamp:1 varPop:1 varSamp:1 covarPop:2 covarSamp:2 corr:2 skewPop:1 skewSamp:1
        kurtPop:1 kurtSamp:1 entropy:1- simpleLinearRegression:2 rankCorr:2 exponentialMovingAverage:2"),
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

/// Types that `CAST` and `JSONExtract` accept. ClickHouse gets the text as a
/// parameter; this keeps out types that are only for storage or are experimental.
pub(crate) fn is_allowed_type(text: &str) -> bool {
    const WORDS: &str = " String Int8 Int16 Int32 Int64 Int128 Int256 UInt8 UInt16 UInt32 UInt64 UInt128 \
        UInt256 Float32 Float64 Bool Date Date32 DateTime DateTime64 UUID IPv4 IPv6 Decimal Array Tuple Map \
        Nullable LowCardinality FixedString ";
    let mut depth = 0i32;
    let mut word = String::new();
    // Names of tuple elements are words too, so an unknown word must be followed
    // by a type.
    let mut names = 0;
    for c in text.chars().chain([')']) {
        if c.is_ascii_alphanumeric() || c == '_' {
            word.push(c);
            continue;
        }
        if !word.is_empty() {
            let number = word.bytes().all(|c| c.is_ascii_digit());
            let known = WORDS.contains(&format!(" {word} "));
            if !number && !known {
                if c != ' ' || depth == 0 {
                    return false;
                }
                names += 1;
            }
            word.clear();
        }
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' | ' ' => {}
            _ => return false,
        }
    }
    !text.trim().is_empty() && depth == -1 && names < 100 && text.len() < 1000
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
            "encrypt",
            "decrypt",
        ] {
            assert!(find(name).is_none(), "{name}");
        }
    }

    #[test]
    fn types() {
        for text in [
            "String",
            "Nullable(Float64)",
            "Array(Tuple(a String, b Int64))",
            "Map(String, String)",
        ] {
            assert!(is_allowed_type(text), "{text}");
        }
        for text in [
            "",
            "Strin",
            "AggregateFunction(sum, Int64)",
            "Array(String",
            "Array(String))",
            "String'",
            "a String",
            "Object('json')",
            "Dynamic",
        ] {
            assert!(!is_allowed_type(text), "{text}");
        }
    }
}
