"""Create the organisation, project, user and API key of a new reference PostHog,
through the same requests its own sign-up page sends. All values are synthetic.

    python3 -I setup.py <base url> <credentials file>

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

    def call(method, url, body=None, key=None):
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
            raise SystemExit(f"setup: {method} {url}: {error.code} {error.read()[:600]!r}") from error

    return call


def main(base, path):
    if os.path.exists(path):
        with open(path) as file:
            saved = json.load(file)
        client()("GET", f"{base}/api/projects/{saved['project_id']}/", key=saved["api_key"])
        return
    call = client()
    call("POST", f"{base}/api/signup/", {
        "first_name": "Reference",
        "email": EMAIL,
        "password": PASSWORD,
        "organization_name": "Reference",
        "role_at_organization": "engineering",
    })
    team = call("GET", f"{base}/api/users/@me/")["team"]
    key = call("POST", f"{base}/api/personal_api_keys/", {"label": "differential", "scopes": ["*"]})
    credentials = {
        "base_url": base,
        "project_id": team["id"],
        "token": team["api_token"],
        "api_key": key["value"],
        "email": EMAIL,
        "password": PASSWORD,
    }
    call("GET", f"{base}/api/projects/{team['id']}/", key=credentials["api_key"])
    with open(path + ".tmp", "w") as file:
        json.dump(credentials, file, indent=1)
    os.replace(path + ".tmp", path)


if __name__ == "__main__":
    main(sys.argv[1].rstrip("/"), sys.argv[2])
