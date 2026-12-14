"""Downloads a version of the Firefox extension Mozilla already signed.

    python tools/amo_signed.py 0.2.3 out.xpi
    python tools/amo_signed.py --newest out.xpi   (newest signed one, any channel)

Uses AMO_JWT_ISSUER / AMO_JWT_SECRET. Exit 0 with the file written, 1 if
that version isn't on addons.mozilla.org (or isn't signed yet).
"""
import base64
import hashlib
import hmac
import json
import os
import sys
import time
import urllib.error
import urllib.request
import uuid

ADDON = "ferry-browser@ferry.app"
API = "https://addons.mozilla.org/api/v5"


def token():
    b64 = lambda d: base64.urlsafe_b64encode(json.dumps(d, separators=(",", ":")).encode()).rstrip(b"=")
    now = int(time.time())
    head = b64({"alg": "HS256", "typ": "JWT"}) + b"." + b64({"iss": os.environ["AMO_JWT_ISSUER"], "jti": str(uuid.uuid4()), "iat": now, "exp": now + 60})
    sig = hmac.new(os.environ["AMO_JWT_SECRET"].encode(), head, hashlib.sha256).digest()
    return (head + b"." + base64.urlsafe_b64encode(sig).rstrip(b"=")).decode()


def get(url):
    req = urllib.request.Request(url, headers={"Authorization": f"JWT {token()}", "User-Agent": "ferry-release"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return r.read()


def main(version, out):
    try:
        v = json.loads(get(f"{API}/addons/addon/{ADDON}/versions/v{version}/"))
    except urllib.error.HTTPError as e:
        print(f"version {version} not on AMO ({e.code})")
        return 1
    f = v.get("file") or {}
    if f.get("status") != "public" or not f.get("url"):
        print(f"version {version} on AMO isn't signed yet ({f.get('status')})")
        return 1
    with open(out, "wb") as o:
        o.write(get(f["url"]))
    print(f"got signed {version} ({v.get('channel')}) from AMO")
    return 0


def newest(out):
    """The newest version Mozilla has signed (listed or unlisted)."""
    url = f"{API}/addons/addon/{ADDON}/versions/?filter=all_with_unlisted&page_size=50"
    try:
        found = json.loads(get(url)).get("results", [])
    except urllib.error.HTTPError as e:
        print(f"no versions from AMO ({e.code})")
        return 1
    key = lambda v: [int(x) if x.isdigit() else 0 for x in v.get("version", "").split(".")]
    for v in sorted(found, key=key, reverse=True):
        f = v.get("file") or {}
        if f.get("status") == "public" and f.get("url"):
            with open(out, "wb") as o:
                o.write(get(f["url"]))
            print(f"got signed {v.get('version')} ({v.get('channel')}) from AMO")
            return 0
    print("no signed version on AMO")
    return 1


if __name__ == "__main__":
    if sys.argv[1] == "--newest":
        sys.exit(newest(sys.argv[2]))
    sys.exit(main(sys.argv[1], sys.argv[2]))
