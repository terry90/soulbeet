//! Turns a built catalog into what servers download: parts, their manifest, and its signature.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use chrono::NaiveDate;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use soulbeet::local_catalog::manifest::{
    self, Generation, Manifest, PackMeta, SigningKey, MANIFEST_FILE, PART_BYTES, SIGNATURE_SUFFIX,
};
use soulbeet::local_catalog::schema::SCHEMA_VERSION;

use crate::error::{BuildError, Result};

/// The signing key, 32 bytes in base64. Never an argument, which others on the machine can see.
pub const SIGNING_KEY: &str = "CATALOG_SIGNING_KEY";

const META: &str = "SELECT value FROM meta WHERE key = ?";

fn unix_time() -> u64 {
    chrono::Utc::now().timestamp().max(0) as u64
}

/// Writes the parts of the catalog and their manifest to `out`, without a signature. Additions
/// need the manifest of the full catalog they belong to, and come with a copy that lists them.
pub fn pack(
    file: &Path,
    out: &Path,
    generation: Generation,
    source_date: NaiveDate,
    additions_to: Option<&Path>,
) -> Result<Manifest> {
    let about = About::read(file)?;
    let full = additions_to.map(|path| {
        let bytes = fs::read(path).map_err(BuildError::file(path))?;
        Ok::<_, BuildError>(Manifest::parse(&bytes)?)
    });
    let full = full.transpose()?;
    let base = full.as_ref().map(|full| full.generation.to_string());
    if about.base != base {
        let named = |base: &Option<String>| match base {
            Some(base) => format!("additions to {base}"),
            None => "a full catalog".to_string(),
        };
        let problem = format!("it is {}, not {}", named(&about.base), named(&base));
        return Err(BuildError::Snapshot(problem));
    }
    let meta = PackMeta {
        generation,
        issue: unix_time(),
        source_date,
        counts: about.rows,
        popularity: None,
        last_album: about.last_album,
        part_bytes: PART_BYTES,
    };
    remove_signature(&out.join(MANIFEST_FILE))?;
    match full {
        Some(full) => manifest::pack_additions(file, out, meta, full),
        None => manifest::pack_unsigned(file, out, meta),
    }
    .map_err(BuildError::file(out))
}

/// The signature of an earlier manifest does not fit a new one.
fn remove_signature(manifest: &Path) -> Result<()> {
    let stale = signature_of(manifest);
    match fs::remove_file(&stale) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(BuildError::file(&stale)(e)),
        _ => Ok(()),
    }
}

/// Lists `generation` as withdrawn in `manifest`, which has to be signed again.
pub fn withdraw(manifest: &Path, generation: Generation) -> Result<()> {
    let bytes = fs::read(manifest).map_err(BuildError::file(manifest))?;
    let mut changed = Manifest::parse(&bytes)?;
    changed.withdraw(generation, unix_time());
    remove_signature(manifest)?;
    let bytes = serde_json::to_vec_pretty(&changed).expect("a manifest is plain data");
    fs::write(manifest, bytes).map_err(BuildError::file(manifest))
}

/// What a file this version of the builder wrote says about itself.
struct About {
    rows: BTreeMap<String, u64>,
    last_album: Option<u64>,
    /// The full catalog of additions.
    base: Option<String>,
}

impl About {
    fn read(file: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let schema: u32 = db.query_row(META, ["schema"], |row| row.get(0))?;
        if schema != SCHEMA_VERSION {
            let problem = format!("it has schema {schema}, and this packs {SCHEMA_VERSION}");
            return Err(BuildError::Snapshot(problem));
        }
        let mut rows =
            db.prepare("SELECT substr(key, 6), value FROM meta WHERE key GLOB 'rows.*'")?;
        let rows = rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(Self {
            rows: rows.collect::<rusqlite::Result<_>>()?,
            last_album: db
                .query_row(META, ["last_album"], |row| row.get(0))
                .optional()?,
            base: db.query_row(META, ["base"], |row| row.get(0)).optional()?,
        })
    }
}

fn signature_of(manifest: &Path) -> PathBuf {
    let mut name = manifest.as_os_str().to_owned();
    name.push(SIGNATURE_SUFFIX);
    name.into()
}

/// Writes the signature of `manifest` next to it. `key` is what `SIGNING_KEY` holds.
pub fn sign(manifest: &Path, key: &str) -> Result<PathBuf> {
    let seed = (BASE64.decode(key.trim()).ok())
        .and_then(|raw| <[u8; 32]>::try_from(raw).ok())
        .ok_or(BuildError::Key)?;
    let bytes = fs::read(manifest).map_err(BuildError::file(manifest))?;
    Manifest::parse(&bytes)?;
    let signature = signature_of(manifest);
    let signed = manifest::sign(&bytes, &SigningKey::from_bytes(&seed));
    fs::write(&signature, signed).map_err(BuildError::file(&signature))?;
    Ok(signature)
}

/// Writes a new signing key to a file that must not exist yet, and returns its public half.
pub fn keygen(private: &Path) -> Result<String> {
    let mut seed = [0; 32];
    getrandom::fill(&mut seed)
        .map_err(|e| BuildError::file(private)(io::Error::other(e.to_string())))?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(private)
        .and_then(|mut file| writeln!(file, "{}", BASE64.encode(seed)))
        .map_err(BuildError::file(private))?;
    let public = SigningKey::from_bytes(&seed).verifying_key();
    Ok(BASE64.encode(public.to_bytes()))
}

#[cfg(test)]
mod tests {
    use soulbeet::local_catalog::manifest::VerifyingKey;

    use super::*;
    use crate::fixture;

    fn packed(dir: &Path) -> (PathBuf, Manifest) {
        let db = dir.join("catalog.db");
        fixture::build_snapshot(&db).unwrap();
        let out = dir.join("out");
        let manifest = pack(
            &db,
            &out,
            "20261230-002619-2".parse().unwrap(),
            "2026-12-30".parse().unwrap(),
            None,
        )
        .unwrap();
        (out, manifest)
    }

    fn public(key: &str) -> VerifyingKey {
        let bytes: [u8; 32] = BASE64.decode(key).unwrap().try_into().unwrap();
        VerifyingKey::from_bytes(&bytes).unwrap()
    }

    #[test]
    fn packing_needs_no_key_and_lists_what_the_catalog_holds() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("out")).unwrap();
        let stale = dir.path().join("out/manifest.json.sig");
        fs::write(&stale, "of an earlier manifest").unwrap();

        let (out, manifest) = packed(dir.path());

        assert!(!stale.exists());
        assert!(out.join(MANIFEST_FILE).exists() && out.join(&manifest.parts[0].name).exists());
        assert_eq!(manifest.generation.to_string(), "20261230-002619-2");
        let db = rusqlite::Connection::open(dir.path().join("catalog.db")).unwrap();
        let recordings: u64 = db
            .query_row("SELECT count(*) FROM recording", [], |row| row.get(0))
            .unwrap();
        assert_eq!(manifest.counts.get("recording"), Some(&recordings));
    }

    #[test]
    fn only_a_built_catalog_is_packed() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("other.db");
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute_batch("CREATE TABLE meta (key, value); INSERT INTO meta VALUES ('schema', 99)")
            .unwrap();
        for file in [db, dir.path().join("missing.db")] {
            let packed = pack(
                &file,
                &dir.path().join("out"),
                "20261230-002619-1".parse().unwrap(),
                "2026-12-30".parse().unwrap(),
                None,
            );
            assert!(packed.is_err(), "{}", file.display());
        }
        assert!(!dir.path().join("missing.db").exists());
        assert!(!dir.path().join("out").join(MANIFEST_FILE).exists());
    }

    /// Additions as far as packing looks at them.
    fn additions(file: &Path, base: &str) {
        let db = Connection::open(file).unwrap();
        db.execute_batch("CREATE TABLE meta (key, value)").unwrap();
        for (key, value) in [("schema", "1"), ("rows.album", "7"), ("base", base)] {
            let value = value.parse::<i64>().map_or_else(
                |_| rusqlite::types::Value::from(value.to_string()),
                rusqlite::types::Value::from,
            );
            db.execute("INSERT INTO meta VALUES (?, ?)", (key, value))
                .unwrap();
        }
    }

    #[test]
    fn additions_are_packed_only_with_the_catalog_they_belong_to() {
        let dir = tempfile::tempdir().unwrap();
        let (out, full) = packed(dir.path());
        let of = out.join(MANIFEST_FILE);
        let new = dir.path().join("new");
        let day = "2027-01-30".parse().unwrap();
        let generation = "20270130-002619-1".parse().unwrap();
        let pack_it = |file: &Path, of: Option<&Path>| pack(file, &new, generation, day, of);

        let (right, wrong) = (dir.path().join("right.db"), dir.path().join("wrong.db"));
        additions(&right, "20261230-002619-2");
        additions(&wrong, "20261230-002619-1");
        assert!(pack_it(&wrong, Some(&of)).is_err());
        assert!(pack_it(&right, None).is_err());
        assert!(pack_it(&dir.path().join("catalog.db"), Some(&of)).is_err());
        assert!(!new.exists());

        let both = pack_it(&right, Some(&of)).unwrap();
        let listed = both.additions.unwrap();
        assert_eq!(
            (listed.base, listed.generation),
            (full.generation, generation)
        );
        assert_eq!(listed.counts, [("album".to_string(), 7)].into());
        assert_eq!((both.generation, both.parts), (full.generation, full.parts));
        assert!(new.join(&listed.parts[0].name).exists());
    }

    #[test]
    fn a_server_accepts_a_manifest_signed_with_a_key_of_ones_own() {
        let dir = tempfile::tempdir().unwrap();
        let (out, manifest) = packed(dir.path());
        let private = dir.path().join("private.key");
        let public = public(&keygen(&private).unwrap());

        let key = fs::read_to_string(&private).unwrap();
        let signature = sign(&out.join(MANIFEST_FILE), &key).unwrap();

        assert_eq!(signature, out.join("manifest.json.sig"));
        let read = Manifest::verified(
            &fs::read(out.join(MANIFEST_FILE)).unwrap(),
            &fs::read_to_string(signature).unwrap(),
            &[public],
        );
        assert_eq!(read, Ok(manifest));
    }

    #[test]
    #[cfg(unix)]
    fn a_private_key_is_readable_by_its_owner_alone_and_never_replaced() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let private = dir.path().join("private.key");
        let first = keygen(&private).unwrap();
        let kept = fs::read_to_string(&private).unwrap();
        assert_eq!(
            fs::metadata(&private).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(keygen(&private).is_err());
        assert_eq!(fs::read_to_string(&private).unwrap(), kept);
        assert_ne!(keygen(&dir.path().join("second.key")).unwrap(), first);
    }

    #[test]
    fn a_refused_key_or_manifest_leaves_no_signature_and_tells_no_secret() {
        let dir = tempfile::tempdir().unwrap();
        let (out, _) = packed(dir.path());
        let key = BASE64.encode([7; 32]);
        for wrong in ["", "not a key!", &BASE64.encode([7; 31]), &key[1..]] {
            let refused = sign(&out.join(MANIFEST_FILE), wrong).unwrap_err();
            let told = format!("{refused} {refused:?}");
            assert!(wrong.is_empty() || !told.contains(wrong), "{told}");
        }
        let other = out.join("other.json");
        fs::write(&other, "{}").unwrap();
        assert!(sign(&other, &key).is_err());
        assert!(!out.join("manifest.json.sig").exists());
        assert!(!out.join("other.json.sig").exists());
    }
}
