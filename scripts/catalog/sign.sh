#!/usr/bin/env bash
# sign.sh <manifest.json> <public keys>
# Signs a catalog manifest with the key in CATALOG_SIGNING_KEY (32 bytes in base64) and writes
# <manifest.json>.sig when one of the public keys accepts the signature. Needs openssl alone, so
# that nothing else runs where the key is.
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

# The fixed bytes make a raw Ed25519 key into what openssl reads. The private key stays in the pipe.
{
  printf '\x30\x2e\x02\x01\x00\x30\x05\x06\x03\x2b\x65\x70\x04\x22\x04\x20'
  printf '%s' "$key" | base64 -d
} | openssl pkeyutl -sign -rawin -keyform DER -inkey /dev/stdin \
  -in "$work/signed" -out "$work/signature"

while read -r public || [ -n "$public" ]; do
  case $public in '' | '#'*) continue ;; esac
  {
    printf '\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00'
    printf '%s' "$public" | base64 -d
  } >"$work/public.der"
  if openssl pkeyutl -verify -rawin -pubin -keyform DER -inkey "$work/public.der" \
    -in "$work/signed" -sigfile "$work/signature" >/dev/null 2>&1; then
    base64 -w0 "$work/signature" >"$manifest.sig"
    exit 0
  fi
done <"$keys"

echo "The signing key does not belong to a public key in $keys." >&2
exit 1
