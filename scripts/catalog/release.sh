#!/usr/bin/env bash
# Prints the GitHub release for catalogs of the layout in this tree. Each layout has its own, so
# that an older Soulbeet keeps finding the last catalog it can read.
set -euo pipefail

schema=$(dirname "$0")/../../lib/soulbeet/src/local_catalog/schema.rs
layout=$(sed -nE 's/^pub const SCHEMA_VERSION: u32 = ([0-9]+);$/\1/p' "$schema")
[[ $layout =~ ^[0-9]+$ ]] || {
  echo "$schema does not tell the layout." >&2
  exit 1
}
echo "catalog-$layout"
