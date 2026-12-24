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
| `TRUSTED_PROXIES` | `0` | How many proxies in front add to `X-Forwarded-For`. `compose.yml` sets `1` |
| `CLIENT_IP_HEADER` | none | Only behind a tunnel: the header with the address of the visitor, such as `CF-Connecting-IP`. It counts only with the right `TRUSTED_PROXIES`, not `0`, and if the request comes from a private network, as the end of a tunnel does. **Whoever reaches the app from there without the tunnel can invent it.** See [operations](operations.md#behind-a-cloudflare-tunnel) |
| `GEOIP_DATABASE` | built in | Another file with the places of addresses, in MaxMind's format. See [install.md](install.md#3-countries-and-cities) |
| `CACHE_BYTES` | 64 MiB | Limit for all in-process caches together |
| `LOG_MAX_BYTES` | 20 GiB | Size at which the disk log refuses data: two fifths for events, two for recordings, one for logs and traces. See [operations](operations.md) |
| `SIGNUP_ENABLED` | `false` | Anyone may make an account. The first one always works |
| `ALLOWED_PRIVATE_HOSTS` | none | Names, addresses and ranges in your own network that may be called, with commas: `ntfy.lan, 192.168.1.5, 10.1.0.0/16`. See below |
| `ALLOW_PRIVATE_NETWORK` | `false` | All private addresses may be called |
| `MIRROR_URL`, `MIRROR_MARKER` | none | Old instance that gets a copy of every event, log and span, and the value that marks those copies. Never change the marker during a migration |
| `SMTP_URL`, `EMAIL_FROM` | none | Without them, admins see links instead of users getting them by e-mail |
| `S3_BUCKET`, `S3_REGION`, `S3_ENDPOINT`, `S3_ACCESS_KEY_ID`, `S3_SECRET_ACCESS_KEY` | none | Store files in S3 instead of `DATA_DIR` |
| `RUST_LOG` | `info` | Log level |

## Requests to other servers
Destinations, webhooks of alerts and subscriptions, batch exports and source maps go to addresses that people
type in, or that come with an event. Addresses in private networks are refused, so that nobody can reach your
databases or the server itself this way. This is checked when an address is saved, for each connection
after its name was looked up, and for each redirect.

If a service of yours is in the same network, put it into `ALLOWED_PRIVATE_HOSTS`. A name allows all addresses that
it points to, and an entry allows all ports. `ALLOW_PRIVATE_NETWORK` opens everything, also the databases, to
everybody who can edit a project, and, through source maps, to everybody who can send events.
The addresses where clouds keep the passwords of a machine, such as `169.254.169.254`, stay closed unless the
address itself is in `ALLOWED_PRIVATE_HOSTS`.

Servers in these settings (databases, S3, SMTP, the mirror) are not checked.
