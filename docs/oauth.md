# Connecting apps with OAuth

An assistant that knows only the address `/mcp` lets its user sign in here and choose what it may do. OAuth 2.1, as MCP
2026-07-28 wants it. Code: `crates/api/src/accounts/oauth`, `web/src/features/oauth`, migration `0073_oauth.sql`.

| Address | |
|---|---|
| `/.well-known/oauth-protected-resource[/mcp]`, `/.well-known/oauth-authorization-server` | Where everything is |
| `/oauth/authorize` | The page where a person allows an app something. It uses `/api/oauth/authorize/` |
| `/oauth/register` | For clients without a document of their own |
| `/oauth/token`, `/oauth/revoke`, `/oauth/introspect`, `/oauth/userinfo` | For the app |
| `/api/oauth/apps/` | The apps that a person has connected. The page is in the settings |

## Rules
- **Who asks:** the address of a document with the metadata of the client (CIMD), or an id from `/oauth/register`.
  Clients have no secret. A document is read only for someone who is signed in, never from a private network (also not
  with `ALLOW_PRIVATE_NETWORK`), without redirects, up to 16 KB, and again after a day.
- **Where the answer goes:** exactly to a registered address. Only a program on the same computer may have another port.
  Allowed are `https://`, `http://` of this computer, schemes with a dot, and those in `APP_SCHEMES`.
- **The page** shows the exact address and host, since a name can be made up. It is never shown in a frame, preselects
  only reading, and sends nothing anywhere before a button is pressed. Errors in the client or its address stay on it.
- **PKCE** only with S256. A code works once, for 60 seconds. If it comes again, the app is disconnected.
- **Tokens:** `pha_` for an hour. `phr_` for 30 days, works once and is replaced. An old one that comes again after 10
  seconds disconnects the app. Only hashes are stored.
- **Rights:** a token counts like a personal API key with the chosen scopes, projects and organisations, checked in the same
  places with each request. Never `*`, never more than the person has, and it can make no keys and connect no apps.
  An organisation that allows its members no personal API keys keeps out their apps too.
- A tool that needs more answers 403 with the scopes to ask for, and the client can ask the person again.
- A new password disconnects all apps, whether it was set by a link or in the settings.
