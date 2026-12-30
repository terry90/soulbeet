//! What a published catalog consists of: one SQLite file, cut into parts that are compressed on
//! their own, a small one of the same kind with the albums that are newer, and a signed manifest
//! that lists both. The builder packs it, a server unpacks it.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::path::Path;
use std::str::FromStr;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use chrono::NaiveDate;
use ed25519_dalek::{Signature, Signer};
pub use ed25519_dalek::{SigningKey, VerifyingKey};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use super::schema::{reads, OtherLayout, SCHEMA_VERSION};

/// Ed25519 public keys whose catalogs every server accepts: the one in use, then a spare whose
/// private half stays offline. A server in the field knows only the ones it was released with.
pub const TRUSTED_KEYS: &[[u8; 32]] = &[];

/// How a catalog is cut, compressed and listed.
pub const FORMAT: u32 = 1;

pub const MANIFEST_FILE: &str = "manifest.json";
/// Added to the manifest's name.
pub const SIGNATURE_SUFFIX: &str = ".sig";
/// How much of the file one part holds.
pub const PART_BYTES: u64 = 256 * 1024 * 1024;

pub const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
pub const MAX_SIGNATURE_BYTES: usize = 1024;
const MAX_FILE_BYTES: u64 = 64_000_000_000;
const MAX_PART_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_PARTS: usize = 4096;
const MAX_COUNTS: usize = 64;
const MAX_WITHDRAWN: usize = 1000;
/// Nothing could follow the highest number there is.
const MAX_ISSUE: u64 = 1 << 40;
const MAX_TEXT: usize = 200;

/// Keeps a signature from being valid for anything but a catalog manifest.
const DOMAIN: &[u8] = b"soulbeet-catalog-manifest-v1\n";
const LEVEL: i32 = 19;

/// `<day>-<time>-<n>`: the export a catalog was built from, and which build of it. It names files
/// and folders, and a later one is newer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Generation {
    day: u32,
    time: u32,
    build: u32,
}

impl fmt::Display for Generation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:08}-{:06}-{}", self.day, self.time, self.build)
    }
}

impl FromStr for Generation {
    type Err = ManifestError;

    fn from_str(text: &str) -> Result<Self, ManifestError> {
        let wrong = || ManifestError::Invalid("generation");
        let mut numbers = text.split('-').map(|n| n.parse::<u32>().ok());
        let mut next = || numbers.next().flatten().ok_or_else(wrong);
        let generation = Generation {
            day: next()?,
            time: next()?,
            build: next()?,
        };
        // Refuses signs, missing or extra zeroes and trailing text.
        if generation.to_string() == text {
            Ok(generation)
        } else {
            Err(wrong())
        }
    }
}

impl Serialize for Generation {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Generation {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        (String::deserialize(from)?.parse()).map_err(serde::de::Error::custom)
    }
}

/// One zstd frame that holds `raw_bytes` of the file from `offset` on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub name: String,
    /// Size and SHA-256 as it is sent.
    pub bytes: u64,
    pub sha256: String,
    pub offset: u64,
    pub raw_bytes: u64,
}

/// Entries that are not listed here are ignored, so that a later version can add some.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    /// Its layout, see `schema::reads`.
    pub schema: u32,
    /// Grows with every manifest that is published, also when the catalog stays the same: the
    /// unix time it was made. A server never goes back to a lower one.
    pub issue: u64,
    /// Files that nobody may use any more, maybe one that is listed here too.
    #[serde(default)]
    pub withdrawn: Vec<Generation>,
    pub generation: Generation,
    pub source_date: NaiveDate,
    pub counts: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub popularity: Option<String>,
    pub file_bytes: u64,
    pub file_sha256: String,
    pub parts: Vec<Part>,
    /// The highest number of a release group in its export. Later ones are in the additions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_album: Option<u64>,
    #[serde(
        default,
        deserialize_with = "if_readable",
        skip_serializing_if = "Option::is_none"
    )]
    pub additions: Option<Additions>,
}

/// None in place of an entry that is not what this version knows.
fn if_readable<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    from: D,
) -> Result<Option<T>, D::Error> {
    let entry = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(entry).ok())
}

/// A small second file with the albums that are newer than the full catalog. Each one replaces
/// the one before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Additions {
    /// The only full catalog it goes with.
    pub base: Generation,
    pub generation: Generation,
    pub source_date: NaiveDate,
    pub counts: BTreeMap<String, u64>,
    pub file_bytes: u64,
    pub sha256: String,
    pub parts: Vec<Part>,
}

/// One of the files that a manifest lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub generation: Generation,
    pub file_bytes: u64,
    pub sha256: String,
    pub parts: Vec<Part>,
}

impl Listed {
    /// What a server downloads.
    pub fn transfer_bytes(&self) -> u64 {
        self.parts.iter().map(|part| part.bytes).sum()
    }
}

impl Additions {
    pub fn listed(&self) -> Listed {
        Listed {
            generation: self.generation,
            file_bytes: self.file_bytes,
            sha256: self.sha256.clone(),
            parts: self.parts.clone(),
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ManifestError {
    #[error("the signature does not fit the manifest")]
    Signature,
    #[error("the manifest is signed with a key this Soulbeet does not know")]
    UnknownKey,
    #[error("the catalog needs a newer Soulbeet")]
    NeedsNewerSoulbeet,
    #[error("the catalog is too old for this Soulbeet")]
    TooOld,
    #[error("the manifest is not valid: {0}")]
    Invalid(&'static str),
}

#[derive(Deserialize)]
struct Versions {
    format: u32,
    schema: u32,
}

impl Manifest {
    /// Reads a manifest that one of `keys` signed. Nothing is parsed before the signature holds.
    pub fn verified(
        bytes: &[u8],
        signature: &str,
        keys: &[VerifyingKey],
    ) -> Result<Self, ManifestError> {
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(ManifestError::Invalid("size"));
        }
        let (public, signature) = (signature.trim().split_once(' '))
            .and_then(|(public, signature)| {
                let public = <[u8; 32]>::try_from(BASE64.decode(public).ok()?).ok()?;
                let signature = Signature::from_slice(&BASE64.decode(signature).ok()?).ok()?;
                Some((public, signature))
            })
            .ok_or(ManifestError::Signature)?;
        let key =
            (keys.iter().find(|key| key.as_bytes() == &public)).ok_or(ManifestError::UnknownKey)?;
        key.verify_strict(&[DOMAIN, bytes].concat(), &signature)
            .map_err(|_| ManifestError::Signature)?;
        Self::parse(bytes)
    }

    /// Reads a manifest whose signature was checked before. Additions that are of no use are left
    /// out, as the full catalog does not need them.
    pub fn parse(bytes: &[u8]) -> Result<Self, ManifestError> {
        let mut manifest = Self::read(bytes)?;
        manifest.check_full()?;
        if manifest.check().is_err() {
            manifest.additions = None;
        }
        Ok(manifest)
    }

    /// The same for whoever publishes it, who has to hear of such additions.
    pub fn parse_whole(bytes: &[u8]) -> Result<Self, ManifestError> {
        #[derive(Deserialize)]
        struct Listed {
            additions: Option<IgnoredAny>,
        }
        let manifest = Self::read(bytes)?;
        manifest.check()?;
        let listed: Listed =
            serde_json::from_slice(bytes).map_err(|_| ManifestError::Invalid("additions"))?;
        valid(
            listed.additions.is_some() == manifest.additions.is_some(),
            "additions",
        )?;
        Ok(manifest)
    }

    fn read(bytes: &[u8]) -> Result<Self, ManifestError> {
        // A later format can look different, so the versions are read on their own first.
        let versions: Versions =
            serde_json::from_slice(bytes).map_err(|_| ManifestError::Invalid("versions"))?;
        match (versions.format.cmp(&FORMAT), reads(versions.schema)) {
            (Ordering::Greater, _) | (_, Err(OtherLayout::TooNew)) => {
                return Err(ManifestError::NeedsNewerSoulbeet)
            }
            (Ordering::Less, _) | (_, Err(OtherLayout::TooOld)) => {
                return Err(ManifestError::TooOld)
            }
            (Ordering::Equal, Ok(())) => {}
        }
        serde_json::from_slice(bytes).map_err(|_| ManifestError::Invalid("fields"))
    }

    /// Returns the names of its parts.
    fn check_full(&self) -> Result<HashSet<String>, ManifestError> {
        valid(self.withdrawn.len() <= MAX_WITHDRAWN, "withdrawn")?;
        valid(self.issue <= MAX_ISSUE, "issue")?;
        valid(
            (self.popularity.as_ref()).is_none_or(|source| source.len() <= MAX_TEXT),
            "popularity",
        )?;
        let mut names = HashSet::new();
        check_file(self.full(), &self.counts, &mut names)?;
        Ok(names)
    }

    fn check(&self) -> Result<(), ManifestError> {
        let mut names = self.check_full()?;
        let Some(additions) = &self.additions else {
            return Ok(());
        };
        valid(additions.base == self.generation, "additions base")?;
        valid(
            additions.generation > self.generation,
            "additions generation",
        )?;
        valid(
            additions.source_date >= self.source_date,
            "additions source_date",
        )?;
        check_file(additions.listed(), &additions.counts, &mut names)
    }

    /// The full catalog.
    pub fn full(&self) -> Listed {
        Listed {
            generation: self.generation,
            file_bytes: self.file_bytes,
            sha256: self.file_sha256.clone(),
            parts: self.parts.clone(),
        }
    }

    /// Lists `generation` as withdrawn. `now` is the unix time.
    pub fn withdraw(&mut self, generation: Generation, now: u64) {
        if !self.withdrawn.contains(&generation) {
            self.withdrawn.push(generation);
        }
        self.issue = now.max(self.issue + 1);
    }
}

fn valid(holds: bool, what: &'static str) -> Result<(), ManifestError> {
    holds.then_some(()).ok_or(ManifestError::Invalid(what))
}

/// `names` are those of all parts, which lie in one folder.
fn check_file(
    file: Listed,
    counts: &BTreeMap<String, u64>,
    names: &mut HashSet<String>,
) -> Result<(), ManifestError> {
    valid(
        (1..=MAX_FILE_BYTES).contains(&file.file_bytes),
        "file_bytes",
    )?;
    valid(is_sha256(&file.sha256), "file_sha256")?;
    valid(
        counts.len() <= MAX_COUNTS && counts.keys().all(|name| name.len() <= MAX_TEXT),
        "counts",
    )?;
    valid((1..=MAX_PARTS).contains(&file.parts.len()), "parts")?;
    let mut offset = 0;
    for part in file.parts {
        valid(
            is_file_name(&part.name) && names.insert(part.name),
            "part name",
        )?;
        valid(is_sha256(&part.sha256), "part sha256")?;
        valid(part.offset == offset, "part offset")?;
        valid(
            (1..=MAX_PART_BYTES).contains(&part.raw_bytes),
            "part raw_bytes",
        )?;
        let largest = zstd::zstd_safe::compress_bound(part.raw_bytes as usize) as u64;
        valid((1..=largest).contains(&part.bytes), "part bytes")?;
        offset += part.raw_bytes;
    }
    valid(offset == file.file_bytes, "sum of parts")
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && (text.bytes()).all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A plain name that stays in its folder and in the address next to the manifest.
fn is_file_name(name: &str) -> bool {
    !name.starts_with('.')
        && (1..=MAX_TEXT).contains(&name.len())
        && (name.bytes()).all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// The detached signature of a manifest, as text: the public key, which tells a server without it
/// that it is too old, and the signature.
pub fn sign(manifest: &[u8], key: &SigningKey) -> String {
    let public = BASE64.encode(key.verifying_key().to_bytes());
    let signature = BASE64.encode(key.sign(&[DOMAIN, manifest].concat()).to_bytes());
    format!("{public} {signature}\n")
}

/// What the file itself cannot tell `pack`.
#[derive(Debug, Clone)]
pub struct PackMeta {
    pub generation: Generation,
    pub issue: u64,
    pub source_date: NaiveDate,
    pub counts: BTreeMap<String, u64>,
    /// Where listener counts came from, when the build had any. Of a full catalog only, like the
    /// next one.
    pub popularity: Option<String>,
    pub last_album: Option<u64>,
    /// `PART_BYTES` for a catalog that is published.
    pub part_bytes: u64,
}

/// Writes the parts of `file`, the manifest and its signature to `out_dir`.
pub fn pack(file: &Path, out_dir: &Path, meta: PackMeta, key: &SigningKey) -> io::Result<Manifest> {
    let manifest = pack_unsigned(file, out_dir, meta)?;
    let bytes = std::fs::read(out_dir.join(MANIFEST_FILE))?;
    std::fs::write(
        out_dir.join(format!("{MANIFEST_FILE}{SIGNATURE_SUFFIX}")),
        sign(&bytes, key),
    )?;
    Ok(manifest)
}

/// Writes the parts and the manifest only, for a build that does not have the signing key.
pub fn pack_unsigned(file: &Path, out_dir: &Path, meta: PackMeta) -> io::Result<Manifest> {
    let name = format!("catalog-{}", meta.generation);
    let cut = cut(file, out_dir, &name, meta.part_bytes)?;
    let manifest = Manifest {
        format: FORMAT,
        schema: SCHEMA_VERSION,
        issue: meta.issue,
        withdrawn: Vec::new(),
        generation: meta.generation,
        source_date: meta.source_date,
        counts: meta.counts,
        popularity: meta.popularity,
        file_bytes: cut.file_bytes,
        file_sha256: cut.sha256,
        parts: cut.parts,
        last_album: meta.last_album,
        additions: None,
    };
    write_manifest(manifest, out_dir)
}

/// Writes the parts of the additions in `file`, and the manifest `of` their full catalog that
/// lists them in place of earlier ones. It has to be signed again.
pub fn pack_additions(
    file: &Path,
    out_dir: &Path,
    meta: PackMeta,
    mut of: Manifest,
) -> io::Result<Manifest> {
    let name = format!("additions-{}", meta.generation);
    let cut = cut(file, out_dir, &name, meta.part_bytes)?;
    of.issue = meta.issue.max(of.issue + 1);
    of.additions = Some(Additions {
        base: of.generation,
        generation: meta.generation,
        source_date: meta.source_date,
        counts: meta.counts,
        file_bytes: cut.file_bytes,
        sha256: cut.sha256,
        parts: cut.parts,
    });
    write_manifest(of, out_dir)
}

fn write_manifest(manifest: Manifest, out_dir: &Path) -> io::Result<Manifest> {
    manifest.check().map_err(io::Error::other)?;
    let bytes = serde_json::to_vec_pretty(&manifest)?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(io::Error::other(ManifestError::Invalid("size")));
    }
    std::fs::write(out_dir.join(MANIFEST_FILE), &bytes)?;
    Ok(manifest)
}

struct Cut {
    file_bytes: u64,
    sha256: String,
    parts: Vec<Part>,
}

/// Writes `file` in compressed parts, which are named `<name>-0000.zst` and so on.
fn cut(file: &Path, out_dir: &Path, name: &str, part_bytes: u64) -> io::Result<Cut> {
    let mut file = File::open(file)?;
    let file_bytes = file.metadata()?.len();
    std::fs::create_dir_all(out_dir)?;

    let mut whole = Sha256::new();
    let mut parts = Vec::new();
    let mut offset = 0;
    while offset < file_bytes {
        let name = format!("{name}-{:04}.zst", parts.len());
        let raw_bytes = part_bytes.min(file_bytes - offset);
        let sent = Hashed::new(BufWriter::new(File::create(out_dir.join(&name))?));
        let mut encoder = zstd::Encoder::new(sent, LEVEL)?;
        encoder.multithread(std::thread::available_parallelism()?.get() as u32)?;
        encoder.set_pledged_src_size(Some(raw_bytes))?;
        let mut raw = Hashing {
            from: (&mut file).take(raw_bytes),
            hash: &mut whole,
        };
        io::copy(&mut raw, &mut encoder)?;
        let mut sent = encoder.finish()?;
        sent.to.flush()?;
        parts.push(Part {
            name,
            bytes: sent.bytes,
            sha256: format!("{:x}", sent.hash.finalize()),
            offset,
            raw_bytes,
        });
        offset += raw_bytes;
    }
    Ok(Cut {
        file_bytes,
        sha256: format!("{:x}", whole.finalize()),
        parts,
    })
}

struct Hashing<'a, R> {
    from: R,
    hash: &'a mut Sha256,
}

impl<R: Read> Read for Hashing<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.from.read(buf)?;
        self.hash.update(&buf[..n]);
        Ok(n)
    }
}

struct Hashed<W> {
    to: W,
    hash: Sha256,
    bytes: u64,
}

impl<W> Hashed<W> {
    fn new(to: W) -> Self {
        Self {
            to,
            hash: Sha256::new(),
            bytes: 0,
        }
    }
}

impl<W: Write> Write for Hashed<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.to.write(buf)?;
        self.hash.update(&buf[..n]);
        self.bytes += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UnpackError {
    #[error("the part ended after {0} bytes")]
    CutShort(u64),
    #[error("the part is not what the manifest lists")]
    Damaged,
    #[error("the part could not be written: {0}")]
    Write(io::Error),
}

/// Writes what one part holds to `W`, never more than the manifest allows. Nothing written counts
/// before `finish` has compared the hash.
pub struct Unpacker<'a, W: Write> {
    part: &'a Part,
    decoder: zstd::stream::write::Decoder<'static, Bounded<W>>,
    hash: Sha256,
    received: u64,
}

impl<'a, W: Write> Unpacker<'a, W> {
    pub fn new(part: &'a Part, to: W) -> io::Result<Self> {
        let to = Bounded {
            to,
            left: part.raw_bytes,
            failed: None,
        };
        Ok(Self {
            part,
            decoder: zstd::stream::write::Decoder::new(to)?,
            hash: Sha256::new(),
            received: 0,
        })
    }

    pub fn write(&mut self, chunk: &[u8]) -> Result<(), UnpackError> {
        self.received += chunk.len() as u64;
        if self.received > self.part.bytes {
            return Err(UnpackError::Damaged);
        }
        self.hash.update(chunk);
        let written = self.decoder.write_all(chunk);
        self.told(written)
    }

    pub fn finish(mut self) -> Result<W, UnpackError> {
        if self.received < self.part.bytes {
            return Err(UnpackError::CutShort(self.received));
        }
        let flushed = self.decoder.flush();
        self.told(flushed)?;
        let to = self.decoder.into_inner();
        if to.left > 0 || format!("{:x}", self.hash.finalize()) != self.part.sha256 {
            return Err(UnpackError::Damaged);
        }
        Ok(to.to)
    }

    /// A failed write of the target is told apart from bytes that are not zstd.
    fn told(&mut self, done: io::Result<()>) -> Result<(), UnpackError> {
        done.map_err(|_| match self.decoder.get_mut().failed.take() {
            Some(e) => UnpackError::Write(e),
            None => UnpackError::Damaged,
        })
    }
}

struct Bounded<W> {
    to: W,
    left: u64,
    failed: Option<io::Error>,
}

impl<W: Write> Write for Bounded<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() as u64 > self.left {
            return Err(io::Error::other("more than the manifest lists"));
        }
        match self.to.write(buf) {
            Ok(n) => {
                self.left -= n as u64;
                Ok(n)
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Err(e),
            Err(e) => {
                let kind = e.kind();
                self.failed = Some(e);
                Err(kind.into())
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn key() -> SigningKey {
        SigningKey::from_bytes(&[7; 32])
    }

    fn meta(part_bytes: u64) -> PackMeta {
        PackMeta {
            last_album: Some(4_700_000),
            generation: "20261230-002619-1".parse().unwrap(),
            issue: 1_798_600_000,
            source_date: "2026-12-30".parse().unwrap(),
            counts: [("recordings".to_string(), 3)].into(),
            popularity: None,
            part_bytes,
        }
    }

    /// 2500 bytes in parts of 1000.
    fn packed(dir: &Path) -> (Vec<u8>, Manifest) {
        let raw: Vec<u8> = (0..2500u32).map(|n| (n * n % 251) as u8).collect();
        std::fs::write(dir.join("catalog.db"), &raw).unwrap();
        let manifest = pack(
            &dir.join("catalog.db"),
            &dir.join("out"),
            meta(1000),
            &key(),
        )
        .unwrap();
        (raw, manifest)
    }

    fn manifest_json() -> Value {
        let dir = tempfile::tempdir().unwrap();
        serde_json::to_value(packed(dir.path()).1).unwrap()
    }

    /// The same catalog with 1500 bytes of additions, which are packed into `out` too.
    fn with_additions(dir: &Path) -> Manifest {
        let (_, full) = packed(dir);
        std::fs::write(dir.join("additions.db"), [9; 1500]).unwrap();
        let meta = PackMeta {
            generation: "20270130-002619-1".parse().unwrap(),
            source_date: "2027-01-30".parse().unwrap(),
            ..meta(1000)
        };
        pack_additions(&dir.join("additions.db"), &dir.join("out"), meta, full).unwrap()
    }

    fn additions_json() -> Value {
        let dir = tempfile::tempdir().unwrap();
        serde_json::to_value(with_additions(dir.path())).unwrap()
    }

    fn read(json: &Value) -> Result<Manifest, ManifestError> {
        Manifest::parse(json.to_string().as_bytes())
    }

    #[test]
    fn a_packed_catalog_unpacks_to_the_same_file() {
        let dir = tempfile::tempdir().unwrap();
        let (raw, manifest) = packed(dir.path());
        let out = dir.path().join("out");
        let bytes = std::fs::read(out.join(MANIFEST_FILE)).unwrap();
        let signature = std::fs::read_to_string(out.join("manifest.json.sig")).unwrap();
        let read = Manifest::verified(&bytes, &signature, &[key().verifying_key()]).unwrap();
        assert_eq!(read, manifest);
        assert_eq!(
            read.parts
                .iter()
                .map(|p| (p.offset, p.raw_bytes))
                .collect::<Vec<_>>(),
            [(0, 1000), (1000, 1000), (2000, 500)]
        );

        let mut file = Vec::new();
        for part in &read.parts {
            let sent = std::fs::read(out.join(&part.name)).unwrap();
            assert_eq!(sent.len() as u64, part.bytes);
            let mut unpacker = Unpacker::new(part, Vec::new()).unwrap();
            for chunk in sent.chunks(7) {
                unpacker.write(chunk).unwrap();
            }
            file.extend(unpacker.finish().unwrap());
        }
        assert_eq!(file, raw);
        assert_eq!(format!("{:x}", Sha256::digest(&file)), read.file_sha256);
    }

    #[test]
    fn only_a_trusted_key_makes_a_manifest_valid() {
        let bytes = manifest_json().to_string().into_bytes();
        let signature = sign(&bytes, &key());
        let other = SigningKey::from_bytes(&[8; 32]).verifying_key();
        let ours = key().verifying_key();

        for keys in [[ours, other], [other, ours]] {
            assert!(Manifest::verified(&bytes, &signature, &keys).is_ok());
        }
        assert!(Manifest::verified(&bytes, signature.trim(), &[ours]).is_ok());
        let refused = |bytes: &[u8], signature: &str| {
            assert_eq!(
                Manifest::verified(bytes, signature, &[ours]),
                Err(ManifestError::Signature)
            );
        };
        let (public, bare) = signature.split_once(' ').unwrap();
        refused(&bytes, "");
        refused(&bytes, "not base64!");
        refused(&bytes, bare);
        refused(&bytes, &format!("{public} {public}"));
        refused(&[&bytes[..], b" "].concat(), &signature);
        // The same key over the bare bytes, as another tool would sign them.
        let undomained = BASE64.encode(key().sign(&bytes).to_bytes());
        refused(&bytes, &format!("{public} {undomained}"));
        // A stranger who claims to be the trusted key.
        let stranger = sign(&bytes, &SigningKey::from_bytes(&[8; 32]));
        let (_, forged) = stranger.split_once(' ').unwrap();
        refused(&bytes, &format!("{public} {forged}"));
    }

    #[test]
    fn a_key_this_version_does_not_know_is_told_apart_from_a_damaged_manifest() {
        let bytes = manifest_json().to_string().into_bytes();
        let signature = sign(&bytes, &SigningKey::from_bytes(&[8; 32]));
        for keys in [&[][..], &[key().verifying_key()]] {
            assert_eq!(
                Manifest::verified(&bytes, &signature, keys),
                Err(ManifestError::UnknownKey)
            );
        }
    }

    #[test]
    fn entries_of_a_later_version_are_ignored() {
        let mut json = manifest_json();
        json["extra"] = json!({"generation": "x", "parts": [{"name": "../a"}]});
        json["parts"][0]["mirror"] = json!("https://example.org");
        json["min_reader"] = json!(99);
        assert_eq!(read(&json), read(&manifest_json()));
        assert!(read(&json).is_ok());
    }

    #[test]
    fn additions_are_listed_beside_a_full_catalog_that_stays_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let (_, full) = packed(dir.path());
        let both = with_additions(dir.path());
        let written = std::fs::read(dir.path().join("out").join(MANIFEST_FILE)).unwrap();
        assert_eq!(Manifest::parse(&written), Ok(both.clone()));

        let additions = both.additions.clone().unwrap();
        assert_eq!(additions.base, full.generation);
        assert_eq!(additions.parts.len(), 2);
        assert_eq!(
            additions.parts[0].name,
            "additions-20270130-002619-1-0000.zst"
        );
        assert!(both.issue > full.issue, "a server takes it for a later one");
        assert_eq!(
            Manifest {
                additions: None,
                issue: full.issue,
                ..both
            },
            full
        );
    }

    #[test]
    fn a_server_that_knows_no_additions_reads_the_full_catalog() {
        /// What the first version read.
        #[derive(Deserialize)]
        struct First {
            generation: Generation,
            file_bytes: u64,
            parts: Vec<Part>,
        }
        let json = additions_json();
        let first: First = serde_json::from_value(json.clone()).unwrap();
        let now = read(&json).unwrap();
        assert_eq!(
            (first.generation, first.file_bytes, first.parts),
            (now.generation, now.file_bytes, now.parts)
        );
        assert!(manifest_json().get("additions").is_none());
    }

    #[test]
    fn additions_that_do_not_belong_to_their_catalog_are_left_out() {
        type Change = fn(&mut Value);
        let changes: [(&str, Change); 13] = [
            ("additions", |m| m["additions"] = json!("another kind")),
            ("additions base", |m| {
                m["additions"]["base"] = json!("20261230-002619-2")
            }),
            ("additions generation", |m| {
                m["additions"]["generation"] = json!("20261230-002619-1")
            }),
            ("additions generation", |m| {
                m["additions"]["generation"] = json!("20261130-002619-9")
            }),
            ("additions source_date", |m| {
                m["additions"]["source_date"] = json!("2026-12-29")
            }),
            ("part name", |m| {
                m["additions"]["parts"][0]["name"] = m["parts"][0]["name"].clone()
            }),
            ("part name", |m| {
                m["additions"]["parts"][0]["name"] = json!("../soulbeet.db")
            }),
            ("part offset", |m| {
                m["additions"]["parts"][1]["offset"] = json!(0)
            }),
            ("sum of parts", |m| {
                m["additions"]["file_bytes"] = json!(1501)
            }),
            ("file_bytes", |m| {
                m["additions"]["file_bytes"] = json!(u64::MAX)
            }),
            ("file_sha256", |m| m["additions"]["sha256"] = json!("AB")),
            ("parts", |m| m["additions"]["parts"] = json!([])),
            ("additions", |m| {
                m["additions"].as_object_mut().unwrap().remove("base");
            }),
        ];
        let whole = |json: &Value| Manifest::parse_whole(json.to_string().as_bytes());
        let right = additions_json();
        assert!(read(&right).unwrap().additions.is_some());
        assert_eq!(whole(&right), read(&right));
        assert!(whole(&manifest_json()).is_ok());
        for (what, change) in changes {
            let mut json = additions_json();
            change(&mut json);
            let full = Manifest {
                additions: None,
                ..read(&right).unwrap()
            };
            assert_eq!(read(&json), Ok(full), "{json}");
            assert_eq!(whole(&json), Err(ManifestError::Invalid(what)), "{json}");
        }
    }

    #[test]
    fn a_withdrawal_gets_a_higher_number_whatever_the_clock_says() {
        let mut manifest = read(&manifest_json()).unwrap();
        let (issue, generation) = (manifest.issue, manifest.generation);
        assert_eq!(manifest.withdrawn, []);
        manifest.withdraw(generation, 5);
        assert_eq!(
            (manifest.issue, &*manifest.withdrawn),
            (issue + 1, &[generation][..])
        );
        manifest.withdraw(generation, issue + 100);
        assert_eq!(
            (manifest.issue, &*manifest.withdrawn),
            (issue + 100, &[generation][..])
        );
        assert_eq!(
            read(&serde_json::to_value(&manifest).unwrap()),
            Ok(manifest)
        );
    }

    #[test]
    fn a_manifest_that_does_not_add_up_is_refused() {
        type Change = fn(&mut Value);
        let changes: [(&str, Change); 19] = [
            ("part name", |m| {
                m["parts"][0]["name"] = json!("../soulbeet.db")
            }),
            ("part name", |m| {
                m["parts"][0]["name"] = json!("/etc/passwd")
            }),
            ("part name", |m| m["parts"][0]["name"] = json!("a%2Fb")),
            ("part name", |m| m["parts"][0]["name"] = json!("https:evil")),
            ("part name", |m| m["parts"][0]["name"] = json!("..")),
            ("part name", |m| m["parts"][0]["name"] = json!("")),
            ("part name", |m| {
                m["parts"][1]["name"] = m["parts"][0]["name"].clone()
            }),
            ("part sha256", |m| m["parts"][0]["sha256"] = json!("AB")),
            ("part offset", |m| m["parts"][1]["offset"] = json!(999)),
            ("part raw_bytes", |m| m["parts"][0]["raw_bytes"] = json!(0)),
            ("part bytes", |m| m["parts"][0]["bytes"] = json!(5_000_000)),
            ("sum of parts", |m| m["file_bytes"] = json!(2501)),
            ("file_bytes", |m| m["file_bytes"] = json!(u64::MAX)),
            ("parts", |m| m["parts"] = json!([])),
            ("fields", |m| m["generation"] = json!("../../etc")),
            ("fields", |m| m["source_date"] = json!("yesterday")),
            ("fields", |m| m["withdrawn"] = json!(["../.."])),
            ("fields", |m| {
                m.as_object_mut().unwrap().remove("issue");
            }),
            ("issue", |m| m["issue"] = json!(u64::MAX)),
        ];
        assert!(read(&manifest_json()).is_ok());
        for (what, change) in changes {
            let mut json = manifest_json();
            change(&mut json);
            assert_eq!(read(&json), Err(ManifestError::Invalid(what)), "{json}");
        }
    }

    #[test]
    fn a_manifest_that_says_something_twice_is_refused() {
        let text = manifest_json().to_string();
        for (once, twice) in [
            ("\"format\":1", "\"format\":1,\"format\":1"),
            ("\"issue\":1798600000", "\"issue\":1,\"issue\":1798600000"),
            (
                "\"withdrawn\":[]",
                "\"withdrawn\":[\"20261230-002619-1\"],\"withdrawn\":[]",
            ),
            (
                "\"file_bytes\":2500",
                "\"file_bytes\":1,\"file_bytes\":2500",
            ),
            ("\"offset\":0", "\"offset\":0,\"offset\":0"),
        ] {
            assert!(text.contains(once), "{once}");
            let changed = text.replacen(once, twice, 1);
            assert!(Manifest::parse(changed.as_bytes()).is_err(), "{twice}");
        }
    }

    #[test]
    fn a_catalog_of_another_time_is_told_apart_from_a_broken_one() {
        let with = |field: &str, version: u32| {
            let mut json = manifest_json();
            json[field] = json!(version);
            read(&json).map(|_| ())
        };
        assert_eq!(
            with("format", FORMAT + 1),
            Err(ManifestError::NeedsNewerSoulbeet)
        );
        assert_eq!(
            with("schema", SCHEMA_VERSION + 1),
            Err(ManifestError::NeedsNewerSoulbeet)
        );
        assert_eq!(with("schema", 0), Err(ManifestError::TooOld));
        // Whatever else a later format changes.
        assert_eq!(
            read(&json!({"format": FORMAT + 1, "schema": 9})),
            Err(ManifestError::NeedsNewerSoulbeet)
        );
    }

    #[test]
    fn generations_are_in_the_order_they_were_built() {
        let generation = |text: &str| text.parse::<Generation>();
        assert!(
            generation("20261230-002619-10").unwrap() > generation("20261230-002619-9").unwrap()
        );
        assert!(
            generation("20270102-002619-1").unwrap() > generation("20261230-235959-9").unwrap()
        );
        assert_eq!(
            generation("20261230-002619-1").unwrap().to_string(),
            "20261230-002619-1"
        );
        for wrong in [
            "",
            "1",
            "20261230-002619",
            "20261230-002619-01",
            "20261230-2619-1",
            "20261230-002619-1-2",
            "20261230-002619-+1",
            "20261230-002619-1/..",
        ] {
            assert!(generation(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_part_is_refused_when_it_is_cut_changed_or_larger_than_listed() {
        let dir = tempfile::tempdir().unwrap();
        let (_, manifest) = packed(dir.path());
        let part = &manifest.parts[0];
        let sent = std::fs::read(dir.path().join("out").join(&part.name)).unwrap();
        let unpack = |part: &Part, sent: &[u8]| {
            let mut unpacker = Unpacker::new(part, Vec::new()).unwrap();
            unpacker.write(sent)?;
            unpacker.finish()
        };
        assert!(unpack(part, &sent).is_ok());
        assert!(matches!(
            unpack(part, &sent[..sent.len() - 1]),
            Err(UnpackError::CutShort(n)) if n == part.bytes - 1
        ));
        for at in 0..sent.len() {
            let mut changed = sent.clone();
            changed[at] ^= 1;
            assert!(
                matches!(unpack(part, &changed), Err(UnpackError::Damaged)),
                "{at}"
            );
        }
        let longer = [&sent[..], b"x"].concat();
        assert!(matches!(unpack(part, &longer), Err(UnpackError::Damaged)));
        // A small part that unpacks to more than it lists stops at the limit.
        for raw_bytes in [part.raw_bytes - 1, part.raw_bytes + 1] {
            let lies = Part {
                raw_bytes,
                ..part.clone()
            };
            assert!(matches!(unpack(&lies, &sent), Err(UnpackError::Damaged)));
        }
    }

    #[test]
    fn a_full_disk_is_not_taken_for_a_damaged_part() {
        struct Full;
        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::StorageFull.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let (_, manifest) = packed(dir.path());
        let part = &manifest.parts[0];
        let sent = std::fs::read(dir.path().join("out").join(&part.name)).unwrap();
        let mut unpacker = Unpacker::new(part, Full).unwrap();
        let written = unpacker
            .write(&sent)
            .and_then(|()| unpacker.finish().map(|_| ()));
        assert!(
            matches!(&written, Err(UnpackError::Write(e)) if e.kind() == io::ErrorKind::StorageFull),
            "{written:?}"
        );
    }
}
