//! Tables of tens of millions of rows in memory, without an allocation per row.

use crate::error::{BuildError, Result};

/// Stands for "no row".
pub const NONE: u32 = u32::MAX;

/// Texts end to end.
#[derive(Default)]
pub struct Texts {
    all: String,
    ends: Vec<u32>,
}

impl Texts {
    pub fn push(&mut self, text: &str) -> Result<u32> {
        self.all.push_str(text);
        let end = u32::try_from(self.all.len());
        self.ends
            .push(end.map_err(|_| BuildError::Export("a column has over 4 GiB".into()))?);
        Ok(self.ends.len() as u32 - 1)
    }

    pub fn of(texts: Vec<String>) -> Result<Self> {
        let mut all = Self::default();
        texts
            .iter()
            .try_for_each(|text| all.push(text).map(|_| ()))?;
        Ok(all)
    }

    pub fn get(&self, row: usize) -> &str {
        let start = row
            .checked_sub(1)
            .map_or(0, |before| self.ends[before] as usize);
        &self.all[start..self.ends[row] as usize]
    }
}

/// Texts that few rows have.
#[derive(Default)]
pub struct SparseTexts {
    rows: Vec<u32>,
    texts: Texts,
}

impl SparseTexts {
    /// Rows come in rising order.
    pub fn push(&mut self, row: usize, text: &str) -> Result<()> {
        self.rows.push(row as u32);
        self.texts.push(text).map(|_| ())
    }

    pub fn get(&self, row: usize) -> Option<&str> {
        let at = self.rows.binary_search(&(row as u32)).ok()?;
        Some(self.texts.get(at))
    }
}

/// The row of each id of the export.
#[derive(Default)]
pub struct Ids(Vec<u32>);

impl Ids {
    pub fn put(&mut self, id: u32, row: usize) {
        let id = id as usize;
        if self.0.len() <= id {
            self.0.resize(id + 1, NONE);
        }
        self.0[id] = row as u32;
    }

    pub fn get(&self, id: u32) -> Option<u32> {
        self.0.get(id as usize).copied().filter(|row| *row != NONE)
    }
}

/// Rows by the row they belong to, each group in rising order.
pub struct Groups {
    starts: Vec<u32>,
    rows: Vec<u32>,
}

impl Groups {
    /// `owner` of a row is `NONE` for one to leave out.
    pub fn new(owners: usize, rows: usize, owner: impl Fn(usize) -> u32) -> Self {
        let mut starts = vec![0; owners + 1];
        for row in 0..rows {
            let owner = owner(row);
            if owner != NONE {
                starts[owner as usize + 1] += 1;
            }
        }
        for at in 1..starts.len() {
            starts[at] += starts[at - 1];
        }
        let mut next = starts.clone();
        let mut grouped = vec![0; starts[owners] as usize];
        for row in 0..rows {
            let owner = owner(row);
            if owner != NONE {
                let at = &mut next[owner as usize];
                grouped[*at as usize] = row as u32;
                *at += 1;
            }
        }
        Self {
            starts,
            rows: grouped,
        }
    }

    pub fn of(&self, owner: usize) -> &[u32] {
        &self.rows[self.starts[owner] as usize..self.starts[owner + 1] as usize]
    }
}

/// `make` of each row, on several threads, in the order of the rows.
pub fn map<T: Send>(rows: std::ops::Range<usize>, make: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(12));
    let share = rows.len().div_ceil(threads).max(256);
    let make = &make;
    std::thread::scope(|scope| {
        let parts: Vec<_> = (rows.clone().step_by(share))
            .map(|start| start..rows.end.min(start + share))
            .map(|part| scope.spawn(move || part.map(make).collect::<Vec<T>>()))
            .collect();
        let mut all = Vec::with_capacity(rows.len());
        for part in parts {
            all.extend(part.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
        }
        all
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_and_their_gaps_read_back() {
        let mut texts = Texts::default();
        for text in ["one", "", "three"] {
            texts.push(text).unwrap();
        }
        assert_eq!([0, 1, 2].map(|row| texts.get(row)), ["one", "", "three"]);

        let mut sparse = SparseTexts::default();
        sparse.push(3, "three").unwrap();
        sparse.push(9, "nine").unwrap();
        assert_eq!(sparse.get(9), Some("nine"));
        assert_eq!(sparse.get(4), None);
    }

    #[test]
    fn rows_are_grouped_by_their_owner() {
        let owners = [2, 0, NONE, 2, 0];
        let groups = Groups::new(3, owners.len(), |row| owners[row]);
        assert_eq!(groups.of(0), [1, 4]);
        assert_eq!(groups.of(1), [0; 0]);
        assert_eq!(groups.of(2), [0, 3]);
    }

    #[test]
    fn many_threads_keep_the_order_of_the_rows() {
        let made = map(5..10_000, |row| row * 2);
        assert!(made.iter().copied().eq((5..10_000).map(|row| row * 2)));
        assert!(map(3..3, |row| row).is_empty());
    }
}
