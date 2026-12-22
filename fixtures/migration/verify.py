"""Checks the secrets and recordings fixtures without a database. See README.md.

Reads each value with code that is separate from the generators: hashlib and a small Snappy decoder. Django checks
the password hashes a second time. Then it runs both generators again and compares what the files hold. Compressed
bytes are not compared, because they depend on the version of zlib.

`--old-rules` forwards events by the rules of an earlier version of the documents, and must fail.
"""

import base64
import gzip
import hashlib
import hmac
import json
import re
import struct
import subprocess
import sys
import tempfile
import uuid
from pathlib import Path

import argon2
import bcrypt
import cramjam
from cryptography.fernet import Fernet, InvalidToken

HERE = Path(__file__).parent
passed = 0
failed: list[str] = []


def check(name: str, ok: bool):
    global passed
    if ok:
        passed += 1
    else:
        failed.append(name)


def same(a, b) -> bool:
    return json.dumps(a, sort_keys=True) == json.dumps(b, sort_keys=True)


# --- secrets ---


def field_keys(env):
    keys = [base64.urlsafe_b64encode(k.encode()) for k in env["ENCRYPTION_SALT_KEYS"].split(",")]
    for secret in [env["SECRET_KEY"], *env["SECRET_KEY_FALLBACKS"].split(",")]:
        for salt in env["SALT_KEY"].split(","):
            keys.append(base64.urlsafe_b64encode(hashlib.pbkdf2_hmac("sha256", secret.encode(), salt.encode(), 100_000)))
    return keys


def decrypt(value: str, keys):
    """Text and number of layers. None if it looks like a token and no key opens it."""
    layers = 0
    while value.startswith("gAAAAA") and layers < 5:
        for key in keys:
            try:
                value = Fernet(key).decrypt(value.encode()).decode()
                break
            except InvalidToken:
                continue
        else:
            return None, layers
        layers += 1
    return value, layers


def walk(value, fn):
    if isinstance(value, dict):
        return {k: walk(v, fn) for k, v in value.items()}
    if isinstance(value, list):
        return [walk(v, fn) for v in value]
    return None if value is None else fn(value)


def password_ok(password: str, stored: str) -> bool:
    algorithm, _, rest = stored.partition("$")
    raw = password.encode()
    if algorithm in ("pbkdf2_sha256", "pbkdf2_sha1"):
        iterations, salt, digest = rest.split("$")
        got = hashlib.pbkdf2_hmac(algorithm[7:], raw, salt.encode(), int(iterations))
        return hmac.compare_digest(base64.b64encode(got).decode(), digest)
    if algorithm == "argon2":
        try:
            return argon2.PasswordHasher().verify("$" + rest, raw)
        except argon2.exceptions.VerifyMismatchError:
            return False
    if algorithm == "bcrypt_sha256":
        return bcrypt.checkpw(hashlib.sha256(raw).hexdigest().encode(), rest.encode())
    if algorithm == "scrypt":
        n, salt, r, p, digest = rest.split("$")
        got = hashlib.scrypt(raw, salt=salt.encode(), n=int(n), r=int(r), p=int(p), maxmem=2**27, dklen=64)
        return base64.b64encode(got).decode() == digest
    return False


def secrets():
    v = json.loads((HERE / "secrets/vectors.json").read_text(encoding="utf-8"))
    keys = field_keys(v["env"])
    for case in v["encrypted_fields"]:
        name = f"encrypted field: {case['name']}"
        if case["shape"] == "json_leaves":
            check(name, same(walk(case["stored"], lambda s: decrypt(s, keys)[0]), case["plain"]))
            continue
        plain, layers = decrypt(case["stored"], keys)
        check(name, same(json.loads(plain) if case["shape"] == "json_string" else plain, case["plain"]))
        if "layers" in case:
            check(name + " (layers)", layers == case["layers"])
    for case in v["flag_payloads"]:
        derived = [base64.urlsafe_b64encode(k.encode()[:32].rjust(32, b"\0")) for k in case["keys"]]
        check(f"flag payload: {case['name']}", decrypt(case["stored"], derived)[0] == case["plain"])
        check(f"flag payload keys differ from field keys: {case['name']}", decrypt(case["stored"], keys)[0] is None)
    for case in v["passwords"]:
        name = f"password: {case['note']}"
        if case["password"] is None:
            check(name, not password_ok("", case["hash"]))
        else:
            check(name, password_ok(case["password"], case["hash"]))
            check(name + " (wrong password)", not password_ok(case["password"] + "x", case["hash"]))
    for case in v["api_keys"]:
        key = case["prefix"] + case["body"]
        candidates = ["sha256$" + hashlib.sha256(key.encode()).hexdigest()]
        for i in (390_000, 260_000):
            digest = hashlib.pbkdf2_hmac("sha256", key.encode(), b"posthog_personal_api_key", i)
            candidates.append(f"pbkdf2_sha256${i}$posthog_personal_api_key${base64.b64encode(digest).decode()}")
        check(f"api key: {case['stored'][:21]}", case["stored"] in candidates)
    shares = v["flag_hashes"]["variants"]
    for case in v["flag_hashes"]["cases"]:
        for field, prefix, salt in (("rollout", case["flag"] + ".", ""), ("variant_hash", case["flag"] + ".", "variant"), ("holdout", "holdout-", "")):
            digest = hashlib.sha1((prefix + case["id"] + salt).encode()).digest()
            # Eight bytes shifted by four bits, as the Rust service does it.
            got = (struct.unpack(">Q", digest[:8])[0] >> 4) / 0xFFFFFFFFFFFFFFF
            check(f"flag hash {field}: {case['flag']} {case['id']}", got == case[field])
        total, chosen = 0.0, None
        for share in shares:
            total += share["rollout_percentage"] / 100
            if case["variant_hash"] < total:
                chosen = share["key"]
                break
        check(f"flag variant: {case['flag']} {case['id']}", chosen == case["variant"])
    ns = uuid.UUID("932979b4-65c3-4424-8467-0b66ec27bc22")
    for case in v["person_uuids"]:
        h = bytearray(hashlib.sha1(ns.bytes + f"{case['team_id']}:{case['distinct_id']}".encode()).digest()[:16])
        h[6], h[8] = h[6] & 0x0F | 0x50, h[8] & 0x3F | 0x80
        check(f"person uuid: {case['distinct_id']}", str(uuid.UUID(bytes=bytes(h))) == case["uuid"])
    t = v["totp"]
    for at, code in t["codes"].items():
        d = hmac.new(bytes.fromhex(t["key_hex"]), struct.pack(">Q", (int(at) - t["t0"]) // t["step"]), "sha1").digest()
        o = d[-1] & 15
        check(f"totp at {at}", str((struct.unpack(">I", d[o:o + 4])[0] & 0x7FFFFFFF) % 10 ** t["digits"]).zfill(t["digits"]) == code)
    return v


def django_agrees(v):
    from django.conf import settings

    names = ("PBKDF2", "PBKDF2SHA1", "Argon2", "BCryptSHA256", "Scrypt")
    settings.configure(PASSWORD_HASHERS=[f"django.contrib.auth.hashers.{n}PasswordHasher" for n in names])
    from django.contrib.auth.hashers import check_password

    for case in v["passwords"]:
        want = case["password"] is not None
        check(f"Django agrees: {case['note']}", check_password(case["password"] or "x", case["hash"]) is want)


# --- recordings ---


def unsnappy(data: bytes) -> bytes:
    """Snappy block format, written from its specification."""
    size = shift = pos = 0
    while True:
        byte = data[pos]
        pos += 1
        size |= (byte & 0x7F) << shift
        shift += 7
        if byte < 0x80:
            break
    out = bytearray()
    while pos < len(data):
        tag = data[pos]
        pos += 1
        kind = tag & 3
        if kind == 0:
            length = tag >> 2
            if length >= 60:
                extra = length - 59
                length = int.from_bytes(data[pos:pos + extra], "little")
                pos += extra
            length += 1
            if pos + length > len(data):
                raise ValueError("cut short")
            out += data[pos:pos + length]
            pos += length
            continue
        if kind == 1:
            length, offset, used = (tag >> 2 & 7) + 4, (tag >> 5) << 8 | data[pos], 1
        else:
            used = 2 if kind == 2 else 4
            length, offset = (tag >> 2) + 1, int.from_bytes(data[pos:pos + used], "little")
        pos += used
        if not 0 < offset <= len(out):
            raise ValueError("bad offset")
        for _ in range(length):
            out.append(out[-offset])
    if len(out) != size:
        raise ValueError("wrong size")
    return bytes(out)


def unpack(value):
    if not isinstance(value, str):
        return value
    raw = value.encode("latin-1")
    if raw[:2] == b"\x1f\x8b":
        return json.loads(gzip.decompress(raw))
    if raw[:4] == b"\x28\xb5\x2f\xfd":
        return json.loads(bytes(cramjam.zstd.decompress(raw)))
    return value


def decode_event(event):
    if event.get("cv") != "2024-10":
        return event
    data = event["data"]
    if event["type"] == 2:
        data = unpack(data)
    elif event["type"] == 3:
        data = {k: unpack(v) if k in ("adds", "removes", "texts", "attributes") else v for k, v in data.items()}
    return {**{k: v for k, v in event.items() if k != "cv"}, "data": data}


def windows(pairs):
    out: dict = {}
    for window, event in pairs:
        out.setdefault(window, []).append(decode_event(event))
    return {w: sorted(e, key=lambda x: x["timestamp"]) for w, e in sorted(out.items())}


def find_block(url: str, stores, seen):
    key, start, end = re.fullmatch(r"s3://[^/]+/([^?]+)\?range=bytes=(\d+)-(\d+)", url).groups()
    for store in stores:
        path = store / "posthog" / key
        if not path.exists():
            continue
        data = path.read_bytes()
        if len(data) <= int(end):
            seen.append(f"cut short in {store.name}")
            continue
        seen.append(store.name)
        return unsnappy(data[int(start):int(end) + 1])
    return None


def recordings():
    root = HERE / "recordings"
    want = json.loads((root / "expected.json").read_text(encoding="utf-8"))
    stores = [root / "stores/seaweedfs", root / "stores/minio"]
    sessions: dict = {}
    for row in want["index"]:
        blocks = zip(row["block_first_timestamps"], row["block_last_timestamps"], row["block_urls"], strict=True)
        sessions.setdefault(row["session_id"], []).extend(blocks)
    where = {}
    for session, blocks in sessions.items():
        seen = where.setdefault(session, [])
        pairs, missing = [], False
        for first, _, url in sorted(blocks):
            text = find_block(url, stores, seen)
            if text is None:
                missing = True
                continue
            lines = [json.loads(line) for line in text.decode().split("\n") if line]
            check(f"first time of a block of {session}", min(e["timestamp"] for _, e in lines) == first)
            pairs += lines
        if blocks:
            check(f"recording v2: {session}", same(None if missing else windows(pairs), want["sessions"][session]))
    check("blocks found in the right store", where["session-a"] == ["minio", "cut short in seaweedfs", "minio", "seaweedfs"])

    pairs, known = [], set()
    for path in sorted((root / "stores/minio/posthog/session_recordings/team_id/1/session_id/session-v1/data").iterdir()):
        # Not splitlines(): packed events hold characters such as U+0085, which it takes for a line end.
        for line in filter(None, gzip.decompress(path.read_bytes()).decode().split("\n")):
            item = json.loads(line)
            for event in item["data"]:
                mark = (item["window_id"], json.dumps(event, sort_keys=True))
                if mark not in known:
                    known.add(mark)
                    pairs.append((item["window_id"], event))
    check("recording v1, repeated event removed", same(windows(pairs), want["sessions"]["session-v1"]))

    lts = json.loads(gzip.decompress((root / "legacy/lts-2022-12-22.json.gz").read_bytes()))
    pairs = [(w, e) for w, events in lts["snapshot_data_by_window_id"].items() for e in events]
    check("recording LTS", same(windows(pairs), want["sessions"]["lts"]))

    rows = [json.loads(x) for x in (root / "legacy/session_recording_events.jsonl").read_text(encoding="utf-8").splitlines()]
    chunks = sorted((json.loads(r["snapshot_data"]) for r in rows), key=lambda c: c["chunk_index"])
    check("all chunks present", len(chunks) == chunks[0]["chunk_count"])
    raw = gzip.decompress(base64.b64decode("".join(c["data"] for c in chunks))).decode("utf-16", "surrogatepass")
    check("recording ClickHouse chunks", same(windows((rows[0]["window_id"], e) for e in json.loads(raw)), want["sessions"]["session-ch"]))


def opened(value):
    """JSON with each compressed string replaced by its format and content."""
    if isinstance(value, dict):
        return {k: opened(v) for k, v in value.items()}
    if isinstance(value, list):
        return [opened(v) for v in value]
    if isinstance(value, str) and value.startswith(("\x1f\x8b", "\x28\xb5\x2f\xfd")):
        return {"packed": "gzip" if value[0] == "\x1f" else "zstd", "content": unpack(value)}
    return value


def json_lines(raw: bytes):
    return [opened(json.loads(line)) for line in raw.decode().split("\n") if line]


def contents(root: Path) -> dict:
    """What each file under recordings holds. Lengths and byte ranges are checked for sense, but left out of the result."""
    out = {}
    expected = json.loads((root / "expected.json").read_text(encoding="utf-8"))
    ranges: dict = {}
    for row in expected["index"]:
        for n, url in enumerate(row["block_urls"]):
            key, start, end = re.fullmatch(r"s3://posthog/([^?]+)\?range=bytes=(\d+)-(\d+)", url).groups()
            ranges.setdefault(key, []).append((int(start), int(end) + 1))
            row["block_urls"][n] = [key, row["session_id"]]
    out["expected.json"] = expected
    for path in (p for p in (root / "stores").rglob("*") if p.is_file()):
        rel, data = path.relative_to(root).as_posix(), path.read_bytes()
        key = rel.split("/posthog/", 1)[1]
        if key not in ranges:
            out[rel] = json_lines(gzip.decompress(data))
            continue
        parts = sorted(ranges[key])
        if [0, *(end for _, end in parts)] != [*(start for start, _ in parts), len(data)]:
            whole = (root / "stores/minio/posthog" / key).read_bytes()
            out[rel] = {"half of the file in minio": data == whole[: len(whole) // 2]}
            continue
        out[rel] = [json_lines(unsnappy(data[start:end])) for start, end in parts]
    out["legacy/lts-2022-12-22.json.gz"] = opened(json.loads(gzip.decompress((root / "legacy/lts-2022-12-22.json.gz").read_bytes())))
    rows = [json.loads(line) for line in (root / "legacy/session_recording_events.jsonl").read_text(encoding="utf-8").splitlines()]
    chunks = [json.loads(row.pop("snapshot_data")) for row in rows]
    data = "".join(c.pop("data") for c in sorted(chunks, key=lambda c: c["chunk_index"]))
    out["legacy/session_recording_events.jsonl"] = [rows, chunks, gzip.decompress(base64.b64decode(data)).decode("utf-16", "surrogatepass")]
    return out


def reproducible():
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        jobs = [
            subprocess.Popen([sys.executable, str(HERE / "secrets/generate.py"), str(out / "vectors.json")]),
            subprocess.Popen([sys.executable, str(HERE / "recordings/generate.py"), str(out)]),
        ]
        check("generators run", all([job.wait() == 0 for job in jobs]))
        check("vectors.json is what the generator writes", (out / "vectors.json").read_bytes() == (HERE / "secrets/vectors.json").read_bytes())
        old, new = contents(HERE / "recordings"), contents(out)
        files = {p.relative_to(HERE / "recordings").as_posix() for d in ("stores", "legacy") for p in (HERE / "recordings" / d).rglob("*") if p.is_file()}
        check("same recording files", old.keys() == new.keys() == files | {"expected.json"})
        for rel in old.keys() | new.keys():
            check(f"reproducible: {rel}", rel in old and rel in new and same(old[rel], new[rel]))


# --- mirror ---


def forward(case, marker):
    """The rules of page 07 for one event."""
    ours, properties = case["ours"], dict(case["ours"]["properties"])
    if "--old-rules" in sys.argv:
        properties.setdefault("$ip", case["client_ip"])
    else:
        if not properties.get("$ip"):
            if case["project"]["we_store_ip"]:
                properties["$ip"] = case["client_ip"]
            else:
                properties.update({"$ip": "0.0.0.0", "$geoip_disable": True})
        properties["$mirrored_by"] = marker
    if case["sent_at"]:
        properties["$sent_at"] = case["sent_at"]
    return {**ours, "properties": properties}


def old_instance(event, project, socket_ip):
    """The steps of PostHog that change the fields compared here: event.ts, prepare-event-step.ts, utils.ts, timestamps.ts."""
    properties = dict(event["properties"])
    if not properties.get("$ip"):
        properties["$ip"] = socket_ip
    if project["anonymize_ips"]:
        del properties["$ip"]
    name = event["event"].encode("utf-16-le")[:400].decode("utf-16-le", "surrogatepass")
    seconds, fraction = event["timestamp"].rstrip("Z").split(".")
    return {**event, "event": name, "timestamp": f"{seconds}.{fraction[:3]}Z", "properties": properties}


def mirror():
    v = json.loads((HERE / "mirror/forward.json").read_text(encoding="utf-8"))
    for case in v["cases"]:
        sent = forward(case, v["marker"])
        check(f"forward: {case['name']}", same(sent, case["forward"]))
        stored = old_instance(sent, case["project"], v["server_ip"])
        check(f"stored by the old side: {case['name']}", same(stored, case["old_stores"]))
        # The GeoIP template replaces a loopback address with a fixed public one, which gives a made-up place.
        check(f"no invented place: {case['name']}", sent["properties"].get("$geoip_disable") is True or sent["properties"].get("$ip") != "127.0.0.1")
        check(f"our server address is not stored: {case['name']}", stored["properties"].get("$ip") != v["server_ip"])


vectors = secrets()
django_agrees(vectors)
recordings()
reproducible()
mirror()
for name in failed:
    print("FAIL", name)
print(f"{passed} passed, {len(failed)} failed")
sys.exit(bool(failed))
