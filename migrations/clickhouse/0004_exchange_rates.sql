-- What one US dollar was worth, for `convertCurrency`. One row for each currency and
-- month (202403), with a rate for each of its days. It is all in memory: about 15 MB.
--
-- The rows are in 0004_exchange_rates.tsv.gz: the rates from 2000 to 2024 in PostHog's
-- `posthog/models/exchange_rate/historical.csv` (MIT, Copyright (c) 2020-2026 PostHog
-- Inc.), where days without a rate have that of the day before.
CREATE TABLE IF NOT EXISTS exchange_rates
(
    currency String,
    month UInt32,
    rates Array(Float64)
)
ENGINE = Join(ANY, LEFT, currency, month)
SETTINGS join_use_nulls = 0;
