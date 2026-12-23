-- The rates of `exchange_rates` (0004) from 2025 on, in the same form.
--
-- Its rows are in 0011_new_exchange_rates.tsv.gz, from the European Central Bank and the U.S.
-- Treasury: `tools/exchange-rates` makes that file and names the sources and their terms. Other
-- than migrations it changes with each version. The server loads it at the start if it goes
-- further than what is here: the row without a currency holds the last day, as 20261222.
CREATE TABLE IF NOT EXISTS new_exchange_rates
(
    currency String,
    month UInt32,
    rates Array(Float64)
)
ENGINE = Join(ANY, LEFT, currency, month)
SETTINGS join_use_nulls = 0, join_any_take_last_row = 1;
