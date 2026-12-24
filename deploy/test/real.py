#!/usr/bin/env python3
"""A user of the real server. Usage: real.py <url> <session file> signup | load <file> <seconds> | check"""
import json, os, ssl, sys, time, urllib.error, urllib.request, uuid

url, session, command = sys.argv[1:4]
# The certificate of a test proxy.
if os.environ.get("INSECURE"):
    ssl._create_default_https_context = ssl._create_unverified_context


class Again(Exception):
    pass


def call(method, path, body=None, headers={}):
    data = None if body is None else json.dumps(body).encode()
    headers = {"content-type": "application/json", "origin": os.environ.get("ORIGIN", url), **headers}
    request = urllib.request.Request(url + path, data, headers, method=method)
    try:
        with urllib.request.urlopen(request, timeout=30) as answer:
            return json.loads(answer.read() or b"null"), answer.headers
    except urllib.error.HTTPError as error:
        # As an SDK does it: events that were not accepted are sent again.
        if command == "load" and error.code >= 500 or error.code in (404, 429) and command == "load":
            raise Again from error
        sys.exit(f"{method} {path}: {error.code} {error.read()[:300]}")
    except (OSError, urllib.error.URLError) as error:
        if command == "load":
            raise Again from error
        raise


if command == "signup":
    _, headers = call("POST", "/api/signup/", {
        "email": "someone@example.com", "password": "correct horse battery staple 42", "organization_name": "Test"})
    cookie = "; ".join(value.split(";")[0] for value in headers.get_all("set-cookie"))
    project = call("GET", "/api/projects/", headers={"cookie": cookie})[0]["results"][0]
    # Off for new projects.
    path = f"/api/environments/{project['environments'][0]['id']}/"
    changed, _ = call("PATCH", path, {"session_recording_opt_in": True}, {"cookie": cookie})
    assert changed["session_recording_opt_in"]
    json.dump([cookie, project["id"], project["api_token"]], open(session, "w"))
    sys.exit()

cookie, project, token = json.load(open(session))


def send(path, body):
    """Until it is accepted."""
    # Longer than any test keeps a disk full or the app down.
    end = time.time() + 420
    while True:
        try:
            return call("POST", path, body)
        except Again:
            if time.time() > end:
                sys.exit(f"{path}: not accepted for 7 minutes")
            time.sleep(0.5)


def event(name, person, properties):
    return {"event": name, "distinct_id": person, "uuid": str(uuid.uuid4()), "properties": properties}


if command == "load":
    end = time.time() + float(sys.argv[5])
    # Each line at once: whoever ends this wants to know all that was accepted.
    with open(sys.argv[4], "a", buffering=1) as sent:
        while time.time() < end:
            anonymous, person, recording = str(uuid.uuid4()), f"user-{uuid.uuid4()}", str(uuid.uuid4())
            events = [event("opened", anonymous, {"$session_id": recording}) for _ in range(5)]
            events.append(event("$identify", person, {"$anon_distinct_id": anonymous, "$set": {"plan": "pro"}}))
            send("/batch/", {"api_key": token, "batch": events})
            now = int(time.time() * 1000)
            send("/s/", {"api_key": token, "event": "$snapshot", "distinct_id": person, "properties": {
                "distinct_id": person, "token": token, "$session_id": recording, "$window_id": recording,
                "$snapshot_bytes": 200, "$snapshot_data": [
                    {"type": 4, "timestamp": now, "data": {"href": "https://example.com", "width": 100, "height": 100}},
                    {"type": 3, "timestamp": now + 1000, "data": {"source": 2, "type": 2, "id": 1, "x": 1, "y": 1}}]}})
            sent.writelines(f"0 {item['uuid']}\n" for item in events)
            time.sleep(0.1)
else:
    headers = {"cookie": cookie}
    query = "SELECT count(), uniq(person_id), countIf(person.properties.plan = 'pro') FROM events WHERE event = '$identify'"
    result = call("POST", f"/api/environments/{project}/query/",
                  {"query": {"kind": "HogQLQuery", "query": query}, "refresh": "force_blocking"}, headers)[0]["results"][0]
    assert result[0] > 0 and result[0] == result[1] == result[2], f"events, persons, persons with properties: {result}"
    # Of `load`: the SDKs of other tests make persons too. Both ids belong to one after the merge.
    persons, path = [], f"/api/projects/{project}/persons/?limit=1000"
    while path:
        page = call("GET", path[path.index("/api/"):], headers=headers)[0]
        persons += [person for person in page["results"] if any(it.startswith("user-") for it in person["distinct_ids"])]
        path = page["next"]
    assert persons and all(len(person["distinct_ids"]) == 2 for person in persons), persons[:2]
