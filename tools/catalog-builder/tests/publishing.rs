//! The commands that turn a built catalog into a published one, as the workflow and somebody who
//! hosts their own run them.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use catalog_builder::fixture;
use soulbeet::local_catalog::manifest::{Manifest, VerifyingKey, TRUSTED_KEYS};
use soulbeet::local_catalog::schema::SCHEMA_VERSION;

fn builder(args: &[&str], key: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_catalog-builder"));
    command.args(args).env_remove("CATALOG_SIGNING_KEY");
    if let Some(key) = key {
        command.env("CATALOG_SIGNING_KEY", key);
    }
    command.output().unwrap()
}

fn told(output: &Output) -> String {
    [&output.stdout[..], &output.stderr[..]]
        .map(String::from_utf8_lossy)
        .concat()
}

fn public(key: &str) -> VerifyingKey {
    let bytes: [u8; 32] = BASE64.decode(key.trim()).unwrap().try_into().unwrap();
    VerifyingKey::from_bytes(&bytes).unwrap()
}

/// The fixture catalog, packed into `dir`.
fn packed(dir: &Path) -> String {
    let db = dir.join("catalog.db");
    fixture::build_snapshot(&db).unwrap();
    let out = dir.join("out");
    let output = builder(
        &[
            "pack",
            "--file",
            db.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--generation",
            "20261230-002619-1",
            "--source-date",
            "2026-12-30",
        ],
        None,
    );
    assert!(output.status.success(), "{}", told(&output));
    out.join("manifest.json").to_str().unwrap().to_string()
}

fn accepted(manifest: &str, key: VerifyingKey) -> bool {
    let bytes = fs::read(manifest).unwrap();
    let signature = fs::read_to_string(format!("{manifest}.sig")).unwrap();
    Manifest::verified(&bytes, &signature, &[key]).is_ok()
}

#[test]
fn a_catalog_packed_and_signed_by_hand_is_one_a_server_accepts() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = packed(dir.path());
    let private = dir.path().join("private.key");

    let keygen = builder(&["keygen", "--out", private.to_str().unwrap()], None);
    assert!(keygen.status.success(), "{}", told(&keygen));
    let key = fs::read_to_string(&private).unwrap();
    assert!(!told(&keygen).contains(key.trim()));
    let public = public(&String::from_utf8(keygen.stdout).unwrap());

    let sign = builder(&["sign", "--manifest", &manifest], Some(&key));
    assert!(sign.status.success(), "{}", told(&sign));
    assert!(!told(&sign).contains(key.trim()));
    assert!(accepted(&manifest, public));
}

#[test]
fn a_catalog_is_withdrawn_by_hand_and_the_manifest_signed_again() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = packed(dir.path());
    let (key, sign) = (BASE64.encode([7; 32]), ["sign", "--manifest", &manifest]);
    assert!(builder(&sign, Some(&key)).status.success());
    let before = Manifest::parse(&fs::read(&manifest).unwrap()).unwrap();

    let name = "20261230-002619-1";
    let withdraw = ["withdraw", "--manifest", &manifest, "--generation", name];
    let output = builder(&withdraw, None);
    assert!(output.status.success(), "{}", told(&output));
    assert!(!Path::new(&format!("{manifest}.sig")).exists());
    let after = Manifest::parse(&fs::read(&manifest).unwrap()).unwrap();
    assert_eq!(after.withdrawn, [name.parse().unwrap()]);
    assert!(after.issue > before.issue);
    assert_eq!(after.parts, before.parts);

    assert!(builder(&sign, Some(&key)).status.success());
    let ours = soulbeet::local_catalog::manifest::SigningKey::from_bytes(&[7; 32]);
    assert!(accepted(&manifest, ours.verifying_key()));
}

#[test]
fn the_release_is_named_after_the_layout() {
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/catalog/release.sh"
    );
    let output = Command::new("bash").arg(script).output().unwrap();
    assert_eq!(told(&output).trim(), format!("catalog-{SCHEMA_VERSION}"));
}

#[test]
fn the_signing_key_comes_from_the_environment_only() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = packed(dir.path());
    let key = BASE64.encode([7; 32]);

    let unset = builder(&["sign", "--manifest", &manifest], None);
    assert!(!unset.status.success());
    assert!(told(&unset).contains("CATALOG_SIGNING_KEY"));
    let argued = builder(&["sign", "--manifest", &manifest, "--key", &key], None);
    assert_eq!(argued.status.code(), Some(2));
    assert!(!told(&argued).contains(&key));
    assert!(!Path::new(&format!("{manifest}.sig")).exists());
}

/// What the publishing workflow signs with: openssl alone, so that no product code runs where the
/// key is.
fn sign_as_the_workflow(manifest: &str, keys: &Path, key: &str) -> Output {
    Command::new("bash")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scripts/catalog/sign.sh"
        ))
        .args([manifest, keys.to_str().unwrap()])
        .env("CATALOG_SIGNING_KEY", key)
        .output()
        .unwrap()
}

#[test]
#[cfg(unix)]
fn the_workflow_signs_what_a_server_accepts_and_only_with_a_listed_key() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = packed(dir.path());
    let ours = builder(
        &["keygen", "--out", dir.path().join("ours").to_str().unwrap()],
        None,
    );
    let ours = String::from_utf8(ours.stdout).unwrap();
    let key = fs::read_to_string(dir.path().join("ours")).unwrap();
    let keys = dir.path().join("public-keys");
    let other = BASE64.encode(
        soulbeet::local_catalog::manifest::SigningKey::from_bytes(&[8; 32])
            .verifying_key()
            .to_bytes(),
    );

    fs::write(&keys, format!("{other}\n")).unwrap();
    let refused = sign_as_the_workflow(&manifest, &keys, &key);
    assert!(!refused.status.success(), "{}", told(&refused));
    assert!(!Path::new(&format!("{manifest}.sig")).exists());

    for wrong in ["", &BASE64.encode([7; 31])] {
        assert!(!sign_as_the_workflow(&manifest, &keys, wrong)
            .status
            .success());
    }

    // An editor may leave the last line without its end.
    fs::write(&keys, format!("# the one in use\n{other}\n{}", ours.trim())).unwrap();
    let signed = sign_as_the_workflow(&manifest, &keys, &key);
    assert!(signed.status.success(), "{}", told(&signed));
    assert!(!told(&signed).contains(key.trim()));
    assert!(accepted(&manifest, public(&ours)));
}

#[test]
fn the_workflow_checks_against_the_keys_that_servers_trust() {
    let listed = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/catalog/public-keys"
    );
    let listed: Vec<[u8; 32]> = fs::read_to_string(listed)
        .unwrap()
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| public(line).to_bytes())
        .collect();
    assert_eq!(listed, TRUSTED_KEYS);
}

/// A runner has no room for the export and the catalog it is built into at the same time.
#[test]
fn the_tables_of_the_export_can_go_once_they_are_read() {
    let dir = tempfile::tempdir().unwrap();
    let export = dir.path().join("export");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    fs::create_dir_all(export.join("mbdump")).unwrap();
    for folder in ["", "mbdump"] {
        for entry in fs::read_dir(fixtures.join(folder)).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                let to = export.join(folder).join(path.file_name().unwrap());
                fs::copy(&path, to).unwrap();
            }
        }
    }
    let db = dir.path().join("catalog.db");
    let build = |more: &[&str]| {
        let mut args = vec![
            "--export",
            export.to_str().unwrap(),
            "--out",
            db.to_str().unwrap(),
            "--generation",
            "20261230-002619-1",
        ];
        args.extend(more);
        let output = builder(&args, None);
        assert!(output.status.success(), "{}", told(&output));
    };

    build(&[]);
    assert!(export.join("mbdump/track").exists());
    build(&["--remove-export"]);
    assert!(db.exists() && !export.join("mbdump").exists());
}
