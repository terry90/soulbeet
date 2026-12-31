#!/usr/bin/env bash
# approval.sh <environment>
# Ends the run unless a job in this environment has to be approved. GitHub creates one that is
# missing as soon as a job names it, and that one asks nobody.
set -euo pipefail

rules=$(gh api "repos/$GITHUB_REPOSITORY/environments/$1")
jq -e '.protection_rules | any(.type == "required_reviewers" and (.reviewers | length) > 0)' \
  <<<"$rules" >/dev/null || {
  echo "::error::The environment $1 asks nobody for approval. Give it a required reviewer." >&2
  exit 1
}
