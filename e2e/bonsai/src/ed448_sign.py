"""RFC 8032 Ed448. Empty context, no prehash. The seed file stays on disk."""

import sys

from cryptography.hazmat.primitives.asymmetric.ed448 import Ed448PrivateKey
from cryptography.hazmat.primitives.serialization import (
    Encoding,
    NoEncryption,
    PrivateFormat,
    PublicFormat,
)


def load(path):
    return Ed448PrivateKey.from_private_bytes(open(path, "rb").read())


cmd = sys.argv[1]
if cmd == "keygen":
    key = Ed448PrivateKey.generate()
    priv = key.private_bytes(Encoding.Raw, PrivateFormat.Raw, NoEncryption())
    pub = key.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)
    open(sys.argv[2], "wb").write(priv)
    open(sys.argv[3], "wb").write(pub)
elif cmd == "sign":
    message = sys.stdin.buffer.read()
    sys.stdout.buffer.write(load(sys.argv[2]).sign(message))
else:
    raise SystemExit("usage: keygen seed pub | sign seed")
