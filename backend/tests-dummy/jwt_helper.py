#!/usr/bin/env python3
"""Helper tes Modul 7 — mint JWT HS256 (stdlib saja) + signature webhook MD5.

Pakai:  python3 jwt_helper.py <user_uuid> <email> <role> <jwt_secret>
        -> mencetak Bearer token (15 menit).
        python3 jwt_helper.py webhook <merchant> <secret> <reff_id>
        -> mencetak signature md5(merchant:secret:reff_id).
"""
import base64
import hashlib
import hmac
import json
import sys
import time


def b64(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


if sys.argv[1] == "webhook":
    _, _, merchant, secret, reff = sys.argv
    print(hashlib.md5(f"{merchant}:{secret}:{reff}".encode()).hexdigest())
    sys.exit(0)

user_id, email, role, secret = sys.argv[1:5]
now = int(time.time())
header = {"alg": "HS256", "typ": "JWT"}
claims = {"sub": user_id, "email": email, "role": role,
          "iat": now, "exp": now + 15 * 60}
signing = f"{b64(json.dumps(header, separators=(',', ':')).encode())}.{b64(json.dumps(claims, separators=(',', ':')).encode())}"
sig = hmac.new(secret.encode(), signing.encode(), hashlib.sha256).digest()
print(signing + "." + b64(sig))
