#!/usr/bin/env bash
# new_albums.sh <catalog>
# Prints the best known albums of a catalog, with their artists.
set -euo pipefail

sqlite3 -readonly -separator ' - ' "$1" "
  SELECT (SELECT group_concat(name, '') FROM (
            SELECT coalesce(c.name, a.name, '') || coalesce(c.join_phrase, '') AS name
            FROM credit c LEFT JOIN artist a ON a.id = c.artist
            WHERE c.id = album.credit ORDER BY c.at)),
         title
  FROM album ORDER BY id LIMIT 25"
