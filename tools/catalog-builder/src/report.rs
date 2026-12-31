use std::path::Path;

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Map, Value};

use crate::error::Result;

/// What is in a snapshot and the bytes that each table and index of it takes.
pub fn report(snapshot: &Path) -> Result<Value> {
    let db = Connection::open_with_flags(snapshot, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let read = |sql: &str| -> Result<Map<String, Value>> {
        let mut statement = db.prepare(sql)?;
        let rows = statement.query_map([], |row| {
            let value = match row.get_ref(1)? {
                ValueRef::Integer(number) => number.into(),
                other => other.as_str()?.into(),
            };
            Ok((row.get(0)?, value))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    };
    let sizes = |kind: &str| {
        read(&format!(
            "SELECT s.name, s.pgsize FROM dbstat s LEFT JOIN sqlite_schema m ON m.name = s.name
             WHERE s.aggregate = TRUE AND ifnull(m.type, 'table') = '{kind}' ORDER BY s.pgsize DESC"
        ))
    };
    let bytes: i64 = db.query_row(
        "SELECT page_count * page_size FROM pragma_page_count, pragma_page_size",
        [],
        |row| row.get(0),
    )?;
    Ok(json!({
        "bytes": bytes,
        "tables": sizes("table")?,
        "indexes": sizes("index")?,
        "meta": read("SELECT key, value FROM meta")?,
        "redirects": read(
            "SELECT CASE kind WHEN 1 THEN 'artist' WHEN 2 THEN 'album' WHEN 3 THEN 'edition'
               WHEN 4 THEN 'recording' ELSE 'track' END, count(*) FROM redirect GROUP BY kind"
        )?,
    }))
}
