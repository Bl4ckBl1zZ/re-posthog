# 4. Secrets, passwords, keys and sessions

Test vectors for everything on this page are in `fixtures/migration/secrets/`.

## 4.1 Settings that the CLI needs

| Variable | Default in code | Used for |
| --- | --- | --- |
| `SECRET_KEY` (hobby `.env`: `POSTHOG_SECRET`) | none | Old field encryption, flag payloads, sessions, signed links |
| `SECRET_KEY_FALLBACKS` | empty | Older values, comma separated |
| `ENCRYPTION_SALT_KEYS` | `00beef0000beef0000beef0000beef00` | Current field encryption, comma separated, each exactly 32 bytes |
| `SALT_KEY` | `0123456789abcdefghijklmnopqrstuvwxyz` | Old field encryption, comma separated |
| `FLAGS_SECRET_KEYS` | empty, then `[SECRET_KEY]` | Encrypted flag payloads |
| `SITE_URL` | | Passkey host name |

The default values matter: an install that never set them has data encrypted with the public default. The CLI must try them last and warn. Take all these from a file or the environment, never as arguments, and never print them.

## 4.2 Encrypted columns

Scheme (`posthog/helpers/encrypted_fields.py`): Fernet tokens (AES-128-CBC with HMAC-SHA256, version byte 0x80, so the text starts with `gAAAAA`). Keys, tried in this order:

1. For each `ENCRYPTION_SALT_KEYS` entry: `urlsafe_b64encode(entry)`. The first one encrypts new values.
2. For each secret in `[SECRET_KEY, *SECRET_KEY_FALLBACKS]`, and inside that for each `SALT_KEY` entry: `urlsafe_b64encode(PBKDF2-HMAC-SHA256(password=secret, salt=salt, 100000 iterations, 32 bytes))`. Decrypt only.

Three things to handle:

- **Nested encryption.** A value that failed to decrypt was returned as it was and later saved again, encrypted once more. Up to 4 layers are known. After each success, look whether the result is a valid token again and repeat, with a limit of 5.
- **Plaintext among ciphertext.** Fields with `ignore_decrypt_errors` can hold values that were never encrypted. Not a token shape means plaintext. A token shape that no key opens is a failure: report table, column and id, never the value.
- **Three shapes.** `EncryptedTextField` is one token. `EncryptedJSONField` encrypts each leaf on its own with `str(value)`, so `true` comes back as `"True"` and `1` as `"1"`; keys are readable and nulls stay null. `EncryptedJSONStringField` encrypts the JSON text as a whole.

| Column | In v1? |
| --- | --- |
| `posthog_identityproviderconfig` (OIDC credentials), `posthog_organizationdomain` SAML and SCIM columns | Only if the target has SSO |
| `posthog_integration.sensitive_config`, `posthog_user_integration` | No |
| `posthog_hogfunction.encrypted_inputs` (destinations and channels of alerts), `posthog_batchexportdestination.config` | Yes, for the kinds that we have |
| Plugin config, warehouse source inputs | No, report how many |
| `posthog_errortracking...` integrations | v2 |
| `logs_logssigningsecret`, `llm_analytics_llmproviderkey` | v3 |

To find what a fork added: sample 20 values of each `text` and `jsonb` column for the prefix `gAAAAA`.

**Re-encrypt, do not carry over.** Decrypt with the source keys, then encrypt with the target's own key in the same step. Keep plaintext in memory only.

## 4.3 Encrypted flag payloads use another scheme

`products/feature_flags/backend/encrypted_flag_payloads.py`, also `rust/feature-flags/src/flags/flag_payload_decryptor.rs`. Applies where `posthog_featureflag.has_encrypted_payloads` is true: each value in `filters.payloads` is a Fernet token.

Key: take the raw bytes of a `FLAGS_SECRET_KEYS` entry (or `SECRET_KEY` if that list is empty). **Cut to the first 32 bytes, or pad on the left with zero bytes to 32**, then url-safe base64. No PBKDF2. The first key encrypts, all of them decrypt.

The decrypted text is a JSON value as a string. `"********* (encrypted)"` as a stored value is a mistake by a client, not a payload.

## 4.4 Password hashes

Django's default hasher list. PostHog does not change it (only tests use MD5, `posthog/settings/web.py`). A stored hash is upgraded at the next login when its algorithm or cost is out of date, so one table holds several generations.

| Prefix | Format | Verify with |
| --- | --- | --- |
| `pbkdf2_sha256` | `pbkdf2_sha256$<iterations>$<salt>$<base64 of 32 bytes>` | PBKDF2-HMAC-SHA256. **Read the iteration count from the string.** Django raises it each release: 216000 (3.1), 260000 (3.2), 320000 (4.0), 390000 (4.1), 600000 (4.2), 720000 (5.0), 870000 (5.1), 1000000 (5.2), 1500000 (6.1) |
| `pbkdf2_sha1` | `pbkdf2_sha1$<iterations>$<salt>$<base64 of 20 bytes>` | |
| `argon2` | `argon2$argon2id$v=19$m=102400,t=2,p=8$<salt>$<hash>` | Remove `argon2`, keep the rest as a PHC string |
| `bcrypt_sha256` | `bcrypt_sha256$$2b$12$<53 characters>` | bcrypt of the **lower-case hex** SHA-256 of the password |
| `scrypt` | `scrypt$<N>$<salt>$<r>$<p>$<base64 of 64 bytes>` | Salt is between N and r |
| `!` + random | unusable password | Social or SSO login only. No password can match |

The base64 is the standard alphabet with padding. The salt is used as UTF-8 text, not decoded. In practice only `pbkdf2_sha256` and `!` are likely. An unknown prefix must be reported and that user sent to a password reset.

**Method:** copy the string. The target checks the old format, then stores its own format on success. Passwords in Django are NFKC-free (no normalisation), so compare the UTF-8 bytes as typed.

`posthog_sharepassword.password_hash` uses the same formats.

## 4.5 API keys

| Kind | Prefix | Stored |
| --- | --- | --- |
| Project token | `phc_`, or none on old teams | Plaintext, public |
| Personal API key | `phx_`, or 43 url-safe characters with no prefix | `posthog_personalapikey.secure_value` |
| Project secret API key | `phs_` | `posthog_projectsecretapikey`, sha256 only. Old ones in plaintext in `posthog_team` (1.2) |
| OAuth access, refresh | `pha_`, `phr_` | Not carried over |

Personal key hash modes over time (`posthog/models/personal_api_key.py`, `posthog/auth.py`):

1. Before migration 0260: plaintext in `value`.
2. `pbkdf2_sha256$260000$posthog_personal_api_key$<base64>`: Django's hasher with a **fixed salt**, so it can be looked up.
3. The same with 390000.
4. Since early 2024: `sha256$<hex of sha256(key)>`.

Lookup order at the target: sha256, then 390000, then 260000. On success store the sha256 form. The PBKDF2 tries are slow, about 0.1 s each, so do them only for keys with a valid shape, cache misses, and rate limit them. A backfill cannot turn 2 and 3 into 4 without the key itself.

Also copy `label`, `mask_value`, `last_used_at`, `expires_at`, `scopes` (null or empty or `["*"]` on old keys means full access), `scoped_teams`, `scoped_organizations`. The user must be active. Keys of the target scope model that do not exist: list them and refuse the key for those, never widen.

## 4.6 Second factor

- **TOTP: portable.** `otp_totp_totpdevice` (django-otp, plaintext): `key` is hex of the secret (convert to bytes, then base32 for an app), `step` 30, `t0` 0, `digits` 6, `tolerance` 1, `drift`, `last_t` (keep it, it stops a code from being used twice), `confirmed` (skip rows where it is false). SHA-1.
- **Backup codes: portable.** `otp_static_staticdevice` and `otp_static_statictoken.token`, plaintext, used once. Hash them at the target.
- "Remember this device" cookies: not portable.
- **Passkeys: only if the host name stays the same.** `posthog_webauthncredential`: `credential_id` bytes, `public_key` as COSE bytes, `algorithm` (-7 ES256, -8 EdDSA, -36 ES512), `counter`, `transports`, `verified`. The relying party id is the host name of `SITE_URL`. With another host name browsers never offer the credential. `check` compares the two host names and lists the users whose only sign-in is a passkey.
- Columns of the django-otp tables come from a third-party package: read `information_schema` first.

## 4.7 Social login and SSO

- `social_auth_usersocialauth`: `provider`, `uid`, `user_id`, `extra_data`. Portable if the target uses the same OAuth application (client id and redirect URL) and the same `uid`: GitHub numeric id, GitLab numeric id, Google the e-mail address (**UNVERIFIED**, the Google backend is set up in `ee/`; `check` can look whether `uid` holds an `@`). Tokens in `extra_data` are not needed.
- The domain rules in `posthog_organizationdomain` say who must use SSO (`sso_enforcement`) and who may join by themselves (`jit_provisioning_enabled`). If the target has no such provider, those users are **locked out**, because they often have an unusable password. `check` lists them: users with a password that starts with `!` and no other method that works at the target.
- SAML is implemented in `ee/`. Its settings are in columns `saml_entity_id`, `saml_acs_url`, `saml_x509_cert` and in newer versions in `posthog_identityproviderconfig`. The identity provider must be set up again for the new service address, unless host name and path stay the same.
- Client ids and secrets are in the environment or `posthog_instancesetting`.

## 4.8 Sessions and signed links

- Web sessions: table `django_session`, signed with `SECRET_KEY`, cookie `sessionid`. Not carried over. Everyone signs in once more. That also proves the password copy.
- Links to password reset, e-mail verification: end at cutover. Pending invites can be kept, since the id is the secret.
- `posthog_sharingconfiguration.access_token` is a plain random string: copy it, and keep the URL paths `/shared/<token>`, `/embedded/<token>` working.
- JWTs for live events, exports, unsubscribe: end at cutover.
