#!/usr/bin/env bash
# verify.sh <manifest.json> <public keys>
# Succeeds when <manifest.json>.sig names one of the public keys and that key signed the manifest.
set -euo pipefail

manifest=$1 keys=$2
read -r public signature <"$manifest.sig" || [ -n "${signature:-}" ]
grep -vE '^(#|$)' "$keys" | grep -xF -- "$public" >/dev/null || {
  echo "The key of the signature is not in $keys." >&2
  exit 1
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
{
  printf 'soulbeet-catalog-manifest-v1\n'
  cat "$manifest"
} >"$work/signed"
printf '%s' "$signature" | base64 -d >"$work/signature"
# The fixed bytes make a raw Ed25519 key into what openssl reads.
{
  printf '\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00'
  printf '%s' "$public" | base64 -d
} >"$work/public.der"
openssl pkeyutl -verify -rawin -pubin -keyform DER -inkey "$work/public.der" \
  -in "$work/signed" -sigfile "$work/signature" >/dev/null 2>&1 || {
  echo "The signature does not fit $manifest." >&2
  exit 1
}
