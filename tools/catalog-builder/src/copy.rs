//! Reads tables in the text format of PostgreSQL's COPY.

use std::borrow::Cow;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use soulbeet::local_catalog::schema::encode_mbid;

use crate::error::{BuildError, Result};

pub type Mbid = [u8; 16];

/// A table of the export with its columns in the order of the official schema.
pub struct Table {
    pub name: &'static str,
    pub columns: &'static [&'static str],
}

pub struct Row<'a> {
    table: &'static str,
    number: u64,
    line: &'a [u8],
    /// Where each field ends in `line`.
    ends: &'a [usize],
}

impl Table {
    /// Gives `take` every row with the places of `columns` in it.
    pub fn read<const N: usize>(
        &self,
        folder: &Path,
        columns: [&str; N],
        mut take: impl FnMut(&Row, [usize; N]) -> Result<()>,
    ) -> Result<()> {
        let places = columns.map(|wanted| {
            (self.columns.iter().position(|column| *column == wanted))
                .unwrap_or_else(|| panic!("{} has no column {wanted}", self.name))
        });
        let path = folder.join(self.name);
        let file = File::open(&path).map_err(BuildError::file(&path))?;
        let mut file = BufReader::with_capacity(1 << 20, file);
        let (mut line, mut ends, mut number) = (Vec::new(), Vec::new(), 0);
        loop {
            line.clear();
            let read = file.read_until(b'\n', &mut line);
            if read.map_err(BuildError::file(&path))? == 0 {
                return Ok(());
            }
            number += 1;
            let is_whole = line.pop() == Some(b'\n');
            ends.clear();
            ends.extend(
                (line.iter().enumerate()).filter_map(|(at, b)| (*b == b'\t').then_some(at)),
            );
            ends.push(line.len());
            let row = Row {
                table: self.name,
                number,
                line: &line,
                ends: &ends,
            };
            if !is_whole {
                return Err(row.wrong("the file ends in the middle of it"));
            }
            if ends.len() != self.columns.len() {
                let (found, wanted) = (ends.len(), self.columns.len());
                return Err(row.wrong(format!("{found} columns in place of {wanted}")));
            }
            take(&row, places)?;
        }
    }
}

impl Row<'_> {
    pub fn wrong(&self, problem: impl Into<String>) -> BuildError {
        BuildError::Row {
            table: self.table,
            line: self.number,
            problem: problem.into(),
        }
    }

    fn raw(&self, column: usize) -> Option<&[u8]> {
        let start = column
            .checked_sub(1)
            .map_or(0, |before| self.ends[before] + 1);
        let field = &self.line[start..self.ends[column]];
        (field != b"\\N").then_some(field)
    }

    fn known<T>(&self, value: Option<T>) -> Result<T> {
        value.ok_or_else(|| self.wrong("a value is missing"))
    }

    pub fn maybe_int(&self, column: usize) -> Result<Option<u32>> {
        let Some(raw) = self.raw(column) else {
            return Ok(None);
        };
        let digits = std::str::from_utf8(raw).ok();
        let int = digits.and_then(|digits| digits.parse().ok());
        let wrong = || self.wrong(format!("{:?} is no number", String::from_utf8_lossy(raw)));
        int.map(Some).ok_or_else(wrong)
    }

    pub fn int(&self, column: usize) -> Result<u32> {
        self.known(self.maybe_int(column)?)
    }

    /// Empty when there is none.
    pub fn text(&self, column: usize) -> Result<Cow<'_, str>> {
        let raw = self.raw(column).unwrap_or_default();
        let not_utf8 = |_| self.wrong("a text is not UTF-8");
        if !raw.contains(&b'\\') {
            return std::str::from_utf8(raw)
                .map(Cow::Borrowed)
                .map_err(not_utf8);
        }
        let mut plain = Vec::with_capacity(raw.len());
        let mut bytes = raw.iter().copied();
        while let Some(byte) = bytes.next() {
            plain.push(match byte {
                b'\\' => match bytes.next() {
                    Some(b'b') => 8,
                    Some(b'f') => 12,
                    Some(b'n') => b'\n',
                    Some(b'r') => b'\r',
                    Some(b't') => b'\t',
                    Some(b'v') => 11,
                    Some(other) => other,
                    None => return Err(self.wrong("a text ends in a lone backslash")),
                },
                other => other,
            });
        }
        let plain = String::from_utf8(plain).map_err(|e| not_utf8(e.utf8_error()))?;
        Ok(Cow::Owned(plain))
    }

    pub fn mbid(&self, column: usize) -> Result<Mbid> {
        let raw = self.known(self.raw(column))?;
        let mbid = std::str::from_utf8(raw).ok().and_then(encode_mbid);
        mbid.ok_or_else(|| self.wrong("an MBID is malformed"))
    }

    pub fn is_true(&self, column: usize) -> Result<bool> {
        match self.raw(column) {
            Some(b"t") => Ok(true),
            Some(b"f") => Ok(false),
            _ => Err(self.wrong("a yes or no is malformed")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const THINGS: Table = Table {
        name: "things",
        columns: &["id", "gid", "name", "length", "video"],
    };
    const GID: &str = "49cb7f86-ab04-4108-a527-3b73e2961584";

    fn read(
        text: &str,
        mut take: impl FnMut(&Row, [usize; 5]) -> Result<()>,
    ) -> std::result::Result<(), String> {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("things"), text).unwrap();
        let columns = ["id", "gid", "name", "length", "video"];
        (THINGS.read(folder.path(), columns, &mut take)).map_err(|e| e.to_string())
    }

    #[test]
    fn a_row_gives_its_values_and_its_nulls() {
        let text = format!("7\t{GID}\tÁ\\tb\\\\N\\n\t\\N\tt\n8\t{GID}\t\t12\tf\n");
        let mut rows = Vec::new();
        let result = read(&text, |row, [id, gid, name, length, video]| {
            assert_eq!(Some(row.mbid(gid)?), encode_mbid(GID));
            let name = row.text(name)?.into_owned();
            rows.push((
                row.int(id)?,
                name,
                row.maybe_int(length)?,
                row.is_true(video)?,
            ));
            Ok(())
        });
        assert_eq!(result, Ok(()));
        let wanted = [
            (7, "Á\tb\\N\n".to_string(), None, true),
            (8, String::new(), Some(12), false),
        ];
        assert_eq!(rows, wanted);
    }

    #[test]
    fn a_damaged_row_says_where_it_is() {
        let good = format!("7\t{GID}\ta\t1\tt\n");
        let first = |row: &Row, [id, gid, name, length, video]: [usize; 5]| {
            row.mbid(gid)?;
            row.text(name)?;
            row.int(length)?;
            row.is_true(video)?;
            row.int(id).map(|_| ())
        };
        for (bad, problem) in [
            (format!("8\t{GID}\ta\t1\n"), "4 columns in place of 5"),
            (
                format!("8\t{GID}\ta\t1\tt"),
                "the file ends in the middle of it",
            ),
            (format!("x\t{GID}\ta\t1\tt\n"), "\"x\" is no number"),
            (format!("\\N\t{GID}\ta\t1\tt\n"), "a value is missing"),
            ("8\t49cb\ta\t1\tt\n".to_string(), "an MBID is malformed"),
            (
                format!("8\t{GID}\ta\\\t1\tt\n"),
                "a text ends in a lone backslash",
            ),
            (format!("8\t{GID}\ta\t1\tyes\n"), "a yes or no is malformed"),
        ] {
            let found = read(&format!("{good}{bad}"), first);
            assert_eq!(found, Err(format!("things, line 2: {problem}")));
        }
    }
}
