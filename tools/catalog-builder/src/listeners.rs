//! Listener counts of recordings, albums and artists: a line is an MBID, a tab and a number.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use soulbeet::local_catalog::schema::encode_mbid;

use crate::copy::Mbid;

/// By MBID.
#[derive(Default)]
pub struct Listeners(Vec<(Mbid, u32)>);

impl Listeners {
    /// All of it or an error: half a file would favor the half that was read.
    pub fn read(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        let mut counts = Vec::new();
        for (at, line) in BufReader::new(file).lines().enumerate() {
            let line = line.map_err(|e| e.to_string())?;
            let count = line
                .split_once('\t')
                .and_then(|(mbid, count)| Some((encode_mbid(mbid)?, count.parse().ok()?)));
            counts.push(count.ok_or_else(|| format!("line {} is malformed", at + 1))?);
        }
        counts.sort_unstable();
        Ok(Self(counts))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// 0 for one that nobody counted.
    pub fn of(&self, mbid: &Mbid) -> u32 {
        let at = self.0.partition_point(|(other, _)| other <= mbid);
        let last = at.checked_sub(1).map(|at| &self.0[at]);
        last.filter(|(other, _)| other == mbid)
            .map_or(0, |(_, count)| *count)
    }
}
