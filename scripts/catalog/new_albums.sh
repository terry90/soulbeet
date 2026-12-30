#!/usr/bin/env bash
# new_albums.sh <catalog>
# Prints the best known albums of a catalog that came out in the two months before it, with their
# artists and dates.
set -euo pipefail

sqlite3 -readonly -separator ' - ' "$1" "
  SELECT (SELECT group_concat(name, '') FROM (
            SELECT coalesce(c.name, a.name, '') || coalesce(c.join_phrase, '') AS name
            FROM credit c LEFT JOIN artist a ON a.id = c.artist
            WHERE c.id = album.credit ORDER BY c.at)),
         title, date
  FROM album
  WHERE date BETWEEN
    (SELECT CAST(strftime('%Y%m%d', value, '-2 months') AS INTEGER) FROM meta WHERE key = 'source_date')
    AND (SELECT CAST(strftime('%Y%m%d', value) AS INTEGER) FROM meta WHERE key = 'source_date')
  ORDER BY id LIMIT 25"
