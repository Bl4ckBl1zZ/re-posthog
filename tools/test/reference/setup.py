"""Create the organisation, project, user and API key of a new reference PostHog,
through the same requests its own sign-up page sends. All values are synthetic.

    python3 -I setup.py <base url> <credentials file> <.env of the stack>

If the credentials file exists it only checks that the key still works.
"""

import http.cookiejar
import json
import os
import sys
import urllib.error
import urllib.request

EMAIL = "reference@example.com"
PASSWORD = "Synthetic-reference-2026!"


def client():
    jar = http.cookiejar.CookieJar()
    opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar))

    def call(method, url, body=None, key=None, refused=None):
        headers = {"Content-Type": "application/json", "Referer": url}
        if key:
            headers["Authorization"] = f"Bearer {key}"
        for cookie in jar:
            if "csrf" in cookie.name:
                headers["X-CSRFToken"] = cookie.value
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(url, data=data, headers=headers, method=method)
        try:
            with opener.open(request, timeout=120) as response:
                return json.loads(response.read() or b"null")
        except urllib.error.HTTPError as error:
            if error.code == refused:
                return None
            raise SystemExit(f"setup: {method} {url}: {error.code} {error.read()[:600]!r}") from error

    return call


def write(path, credentials):
    with open(path + ".tmp", "w", opener=lambda name, flags: os.open(name, flags, 0o600)) as file:
        json.dump(credentials, file, indent=1)
    os.replace(path + ".tmp", path)


def main(base, path, env_file):
    if os.path.exists(path):
        with open(path) as file:
            saved = json.load(file)
        client()("GET", f"{base}/api/projects/{saved['project_id']}/", key=saved["api_key"])
        if "product" not in saved:
            write(path, {"product": "posthog", **saved})
        return
    with open(env_file) as file:
        env = dict(line.rstrip("\n").split("=", 1) for line in file)
    call = client()
    # The account exists already when an earlier set-up stopped halfway.
    if not call("POST", f"{base}/api/login/", {"email": EMAIL, "password": PASSWORD}, refused=400):
        call("POST", f"{base}/api/signup/", {
            "first_name": "Reference",
            "email": EMAIL,
            "password": PASSWORD,
            "organization_name": "Reference",
            "role_at_organization": "engineering",
        })
    team = call("GET", f"{base}/api/users/@me/")["team"]
    key = call("POST", f"{base}/api/personal_api_keys/", {
        "label": "differential", "scopes": ["*"], "scoped_teams": [], "scoped_organizations": []})
    credentials = {
        "product": "posthog",   # tells tests/differential that this is the reference
        "base_url": base,
        "project_id": team["id"],
        "token": team["api_token"],
        "api_key": key["value"],
        "email": EMAIL,
        "password": PASSWORD,
        # Direct access, for the migration tool.
        "postgres_url": "postgres://posthog:posthog@127.0.0.1:20701/posthog",
        "clickhouse_url": "http://127.0.0.1:20702",
        "clickhouse_database": "posthog",
        "s3_endpoint": "http://127.0.0.1:20703",
        "s3_bucket_recordings": "posthog",
        "s3_bucket_files": "posthog-files",
        "s3_access_key_id": env["OBJECT_STORAGE_ACCESS_KEY_ID"],
        "s3_secret_access_key": env["OBJECT_STORAGE_SECRET_ACCESS_KEY"],
        "encryption_salt_keys": env["ENCRYPTION_SALT_KEYS"],
        "secret_key": env["POSTHOG_SECRET"],
    }
    call("PATCH", f"{base}/api/projects/{team['id']}/", {"session_recording_opt_in": True, "timezone": "UTC"}, key=credentials["api_key"])
    write(path, credentials)


if __name__ == "__main__":
    main(sys.argv[1].rstrip("/"), sys.argv[2], sys.argv[3])
