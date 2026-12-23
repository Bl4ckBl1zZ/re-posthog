# Configuration

All settings are environment variables, read once at startup by
`crates/core/src/config.rs`. An empty value counts as not set.

| Variable | Default | Meaning |
|---|---|---|
| `PUBLIC_URL` | required | Address that users open, such as `https://analytics.example.com` |
| `SECRET_KEY` | required | `openssl rand -base64 32`. Losing it makes stored secrets, such as second factors and encrypted flag payloads, unreadable |
| `DATABASE_URL` | required | Postgres |
| `CLICKHOUSE_URL` | required | HTTP address |
| `CLICKHOUSE_DATABASE`, `_USER`, `_PASSWORD` | `analytics`, `default`, empty | |
| `CLICKHOUSE_READ_USER`, `_READ_PASSWORD` | the same user | User for queries. Give it `readonly = 2` and only `SELECT` on this database |
| `LISTEN` | `0.0.0.0:8000` | |
| `DATA_DIR` | `/data` | Disk log in `log`, recordings and other files in `blobs` |
| `TRUSTED_PROXIES` | `0` | How many proxies in front add to `X-Forwarded-For` |
| `GEOIP_DATABASE` | none | File in MaxMind's format |
| `CACHE_BYTES` | 64 MiB | Limit for all in-process caches together |
| `LOG_MAX_BYTES` | 20 GiB | Size at which the disk log refuses data: two fifths for events, two for recordings, one for logs and traces |
| `SIGNUP_ENABLED` | `false` | Anyone may make an account. The first one always works |
| `ALLOW_PRIVATE_NETWORK` | `false` | Webhooks may call private addresses |
| `MIRROR_URL`, `MIRROR_MARKER` | none | Old instance that gets a copy of every event, and the value that marks those copies. Never change the marker during a migration |
| `SMTP_URL`, `EMAIL_FROM` | none | Without them, admins see links instead of users getting them by e-mail |
| `S3_BUCKET`, `S3_REGION`, `S3_ENDPOINT`, `S3_ACCESS_KEY_ID`, `S3_SECRET_ACCESS_KEY` | none | Store files in S3 instead of `DATA_DIR` |
| `RUST_LOG` | `info` | Log level |
