#!/usr/bin/env bash
# sign.sh <manifest.json> <public keys>
# Signs a catalog manifest with the key in CATALOG_SIGNING_KEY (32 bytes in base64) and writes
# <manifest.json>.sig, which names the public key, when that is a listed one. Needs openssl alone,
# so that nothing else runs where the key is.
set -euo pipefail

manifest=$1 keys=$2
key=${CATALOG_SIGNING_KEY:?Missing signing key}
unset CATALOG_SIGNING_KEY
[ "$(printf '%s' "$key" | base64 -d | wc -c)" = 32 ] || {
  echo 'CATALOG_SIGNING_KEY is not 32 bytes in base64' >&2
  exit 1
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
{
  printf 'soulbeet-catalog-manifest-v1\n'
  cat "$manifest"
} >"$work/signed"

# The fixed bytes make a raw Ed25519 key into what openssl reads. It stays in the pipe.
private() {
  printf '\x30\x2e\x02\x01\x00\x30\x05\x06\x03\x2b\x65\x70\x04\x22\x04\x20'
  printf '%s' "$key" | base64 -d
}
private | openssl pkeyutl -sign -rawin -keyform DER -inkey /dev/stdin \
  -in "$work/signed" -out "$work/signature"
public=$(private | openssl pkey -inform DER -in /dev/stdin -pubout -outform DER |
  tail -c 32 | base64 -w0)
printf '%s %s\n' "$public" "$(base64 -w0 "$work/signature")" >"$manifest.sig"

bash "$(dirname "$0")/verify.sh" "$manifest" "$keys" || {
  rm "$manifest.sig"
  exit 1
}
