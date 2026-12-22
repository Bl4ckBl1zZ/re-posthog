"""Writes vectors.json. All plaintexts and keys are made up. Same output on every run.

Passwords and personal key hashes come from Django's own hashers, tokens from the cryptography library.
"""

import base64
import hashlib
import json
import sys
import uuid
from pathlib import Path

from cryptography.fernet import Fernet
from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.kdf.pbkdf2 import PBKDF2HMAC
from django.conf import settings

settings.configure(
    PASSWORD_HASHERS=[
        f"django.contrib.auth.hashers.{n}"
        for n in (
            "PBKDF2PasswordHasher",
            "PBKDF2SHA1PasswordHasher",
            "Argon2PasswordHasher",
            "BCryptSHA256PasswordHasher",
            "ScryptPasswordHasher",
        )
    ]
)
from django.contrib.auth import hashers  # noqa: E402

ENV = {
    "SECRET_KEY": "synthetic-secret-key-for-fixtures-only",
    "SECRET_KEY_FALLBACKS": "synthetic-old-secret-key",
    "ENCRYPTION_SALT_KEYS": "fixture-salt-key-new-00000000001,fixture-salt-key-old-00000000002",
    "SALT_KEY": "fixture-legacy-salt",
    "FLAGS_SECRET_KEYS": "fixture-flags-key-longer-than-thirty-two-bytes,short-flags-key",
}
TIME = 1_700_000_000


def token(key: bytes, text: str, n: int) -> str:
    """A Fernet token with a fixed time and IV, so that the file does not change between runs."""
    iv = hashlib.sha256(f"iv{n}".encode()).digest()[:16]
    return Fernet(key)._encrypt_from_parts(text.encode(), TIME, iv).decode()


def salt_key(k: str) -> bytes:
    assert len(k.encode()) == 32
    return base64.urlsafe_b64encode(k.encode())


def legacy_key(secret: str, salt: str) -> bytes:
    kdf = PBKDF2HMAC(algorithm=hashes.SHA256(), length=32, salt=salt.encode(), iterations=100_000)
    return base64.urlsafe_b64encode(kdf.derive(secret.encode()))


def flag_key(k: str) -> bytes:
    raw = k.encode()
    return base64.urlsafe_b64encode((b"\0" * max(32 - len(raw), 0) + raw)[:32])


def fields():
    new, old = (salt_key(k) for k in ENV["ENCRYPTION_SALT_KEYS"].split(","))
    leg = legacy_key(ENV["SECRET_KEY"], ENV["SALT_KEY"])
    leg_old = legacy_key(ENV["SECRET_KEY_FALLBACKS"], ENV["SALT_KEY"])
    twice = token(new, token(old, "encrypted twice", 5), 6)
    leaves = {"client_id": "abc", "enabled": True, "port": 5432, "nested": {"a": ["x", None]}}
    enc = {
        "client_id": token(new, "abc", 7),
        "enabled": token(new, "True", 8),
        "port": token(new, "5432", 9),
        "nested": {"a": [token(new, "x", 10), None]},
    }
    return [
        {"name": "current key", "shape": "text", "stored": token(new, "plain ünicode 🦔", 1), "plain": "plain ünicode 🦔"},
        {"name": "rotated key", "shape": "text", "stored": token(old, "old salt key", 2), "plain": "old salt key"},
        {"name": "legacy PBKDF2 key", "shape": "text", "stored": token(leg, "legacy", 3), "plain": "legacy"},
        {"name": "legacy key, fallback secret", "shape": "text", "stored": token(leg_old, "legacy fallback", 4), "plain": "legacy fallback"},
        {"name": "nested", "shape": "text", "stored": twice, "plain": "encrypted twice", "layers": 2},
        {"name": "never encrypted", "shape": "text", "stored": "left in plaintext", "plain": "left in plaintext", "layers": 0},
        {"name": "unknown key", "shape": "text", "stored": token(salt_key("unknown-salt-key-000000000000003"), "lost", 11), "plain": None},
        {"name": "JSON, leaves encrypted, types become text", "shape": "json_leaves", "stored": enc, "original": leaves,
         "plain": {"client_id": "abc", "enabled": "True", "port": "5432", "nested": {"a": ["x", None]}}},
        {"name": "JSON, encrypted as a whole", "shape": "json_string", "stored": token(new, json.dumps(leaves), 12), "plain": leaves},
    ]


def flag_payloads():
    keys = ENV["FLAGS_SECRET_KEYS"].split(",")
    return [
        {"name": "first key, cut to 32 bytes", "keys": keys, "stored": token(flag_key(keys[0]), '{"limit": 5}', 20), "plain": '{"limit": 5}'},
        {"name": "second key, padded on the left", "keys": keys, "stored": token(flag_key(keys[1]), '"on"', 21), "plain": '"on"'},
        {"name": "no FLAGS_SECRET_KEYS: SECRET_KEY", "keys": [ENV["SECRET_KEY"]], "stored": token(flag_key(ENV["SECRET_KEY"]), "true", 22), "plain": "true"},
    ]


def passwords():
    pw, uni = "correct horse battery", "pässwörd 🔑"
    h = {x.algorithm: x for x in hashers.get_hashers()}
    pb = h["pbkdf2_sha256"]
    out = [
        {"password": pw, "hash": pb.encode(pw, "fixturesaltAAAA", i), "note": note}
        for i, note in ((260_000, "Django 3.2"), (390_000, "Django 4.1"), (600_000, "Django 4.2"), (pb.iterations, "installed Django"))
    ]
    out.append({"password": uni, "hash": pb.encode(uni, "fixturesaltBBBB", 600_000), "note": "unicode password"})
    out.append({"password": pw, "hash": h["pbkdf2_sha1"].encode(pw, "fixturesaltCCCC", 260_000), "note": "sha1"})
    out.append({"password": pw, "hash": h["argon2"].encode(pw, "fixturesaltDDDD"), "note": "argon2id"})
    out.append({"password": pw, "hash": h["bcrypt_sha256"].encode(pw, "$2b$12$fixturesaltEEEEEEEEEEO"), "note": "bcrypt over hex sha256"})
    out.append({"password": pw, "hash": h["scrypt"].encode(pw, "fixturesaltFFFF"), "note": "scrypt"})
    out.append({"password": None, "hash": "!FixtureUnusablePasswordXXXXXXXXXXXXXXXXXXX", "note": "unusable: social login only"})
    return out


def api_keys():
    # The prefix is apart from the rest so that secret scanners do not take these for real keys.
    pb = hashers.get_hasher("pbkdf2_sha256")
    rows = []
    for prefix, body, kind in (
        ("phx_", "FixturePersonalKeySha256xxxxxxxxxxxxxxxxxxx", "sha256"),
        ("phx_", "FixturePersonalKeyPbkdf2New390000xxxxxxxxxx", 390_000),
        ("", "FixturePersonalKeyPbkdf2Old260000xxxxxxxxxx", 260_000),
        ("phs_", "FixtureProjectSecretKeyxxxxxxxxxxxxxxxxxxxx", "sha256"),
    ):
        key = prefix + body
        if kind == "sha256":
            stored = "sha256$" + hashlib.sha256(key.encode()).hexdigest()
        else:
            stored = pb.encode(key, "posthog_personal_api_key", kind)
        rows.append({"prefix": prefix, "body": body, "stored": stored})
    return rows


def hash01(prefix: str, ident: str, salt: str) -> float:
    return int(hashlib.sha1(f"{prefix}{ident}{salt}".encode()).hexdigest()[:15], 16) / 0xFFFFFFFFFFFFFFF


def buckets():
    out = []
    for key in ("beta-ui", "проверка"):
        for ident in ("alice", "bob", "user-ü", "018f0000-0000-7000-8000-000000000001"):
            v = hash01(f"{key}.", ident, "variant")
            out.append({
                "flag": key, "id": ident, "rollout": hash01(f"{key}.", ident, ""), "variant_hash": v,
                "holdout": hash01("holdout-", ident, ""),
                "variant": "control" if v < 0.3 else "test" if v < 0.8 else None,
            })
    return {"variants": [{"key": "control", "rollout_percentage": 30}, {"key": "test", "rollout_percentage": 50}], "cases": out}


def person_uuids():
    ns = uuid.UUID("932979b4-65c3-4424-8467-0b66ec27bc22")
    return [{"team_id": t, "distinct_id": d, "uuid": str(uuid.uuid5(ns, f"{t}:{d}"))}
            for t, d in ((1, "alice"), (2, "alice"), (1, "anon-1"), (1, "usér 🦔"), (1, "a:b"))]


def build() -> dict:
    return {
        "note": "Synthetic. No value here was ever used by a real installation.",
        "env": ENV, "encrypted_fields": fields(), "flag_payloads": flag_payloads(), "passwords": passwords(),
        "api_keys": api_keys(), "flag_hashes": buckets(), "person_uuids": person_uuids(),
        "totp": {"key_hex": "3132333435363738393031323334353637383930", "digits": 6, "step": 30, "t0": 0,
                 "codes": {"59": "287082", "1111111109": "081804", "20000000000": "353130"}},
    }


if __name__ == "__main__":
    path = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).with_name("vectors.json")
    path.write_text(json.dumps(build(), indent=2, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")
