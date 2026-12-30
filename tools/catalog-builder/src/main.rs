use std::path::PathBuf;
use std::process::ExitCode;

use catalog_builder::{build, pack, report, Base, Options, Result};
use chrono::NaiveDate;
use soulbeet::local_catalog::manifest::Generation;

const USAGE: &str = "usage: catalog-builder --export <folder> --out <file> --generation <name>
                       [--listeners <file>] [--additions-to <manifest>] [--report]
                       [--remove-export]
       catalog-builder pack --file <catalog> --out <folder> --generation <name> --source-date <day>
                       [--additions-to <manifest>]
       catalog-builder withdraw --manifest <file> --generation <name>
       catalog-builder sign --manifest <file>
       catalog-builder keygen --out <file>

Without a command, a catalog is built from an export:
  --export      what mbdump.tar.bz2 unpacks to
  --generation  the name of the export and a number, like 20261230-002619-1
  --listeners   lines of an MBID, a tab and a number of listeners
  --additions-to  the manifest.json of a full catalog. Only the albums that came after it are
                written, in a small file that a server uses together with that catalog
  --report      print the bytes of each table and index as JSON
  --remove-export  delete the tables once they are read, when the disk is small

pack      cuts a catalog into compressed parts and lists them in manifest.json. Additions are
          listed beside the full catalog in a copy of its manifest
withdraw  lists a catalog in manifest.json that servers must stop using. Sign it again after that
sign      writes manifest.json.sig with the key in CATALOG_SIGNING_KEY
keygen    writes a new signing key to a file and prints the public key";

enum Asked {
    Build {
        options: Options,
        /// The manifest of the full catalog.
        additions_to: Option<PathBuf>,
        wants_report: bool,
    },
    Pack {
        file: PathBuf,
        out: PathBuf,
        generation: Generation,
        source_date: NaiveDate,
        additions_to: Option<PathBuf>,
    },
    Withdraw {
        manifest: PathBuf,
        generation: Generation,
    },
    Sign {
        manifest: PathBuf,
    },
    Keygen {
        private: PathBuf,
    },
}

fn asked(mut args: impl Iterator<Item = String>) -> Option<Asked> {
    let first = args.next()?;
    Some(match first.as_str() {
        "pack" => {
            let names = ["--file", "--out", "--generation", "--source-date"];
            let (mut needed, mut additions_to) = (Vec::new(), None);
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--additions-to" => additions_to = Some(args.next()?.into()),
                    _ => needed.push(arg),
                }
            }
            let [file, out, generation, source_date] = values(needed.into_iter(), names)?;
            Asked::Pack {
                file: file.into(),
                out: out.into(),
                generation: generation.parse().ok()?,
                source_date: source_date.parse().ok()?,
                additions_to,
            }
        }
        "withdraw" => {
            let [manifest, generation] = values(args, ["--manifest", "--generation"])?;
            Asked::Withdraw {
                manifest: manifest.into(),
                generation: generation.parse().ok()?,
            }
        }
        "sign" => {
            let [manifest] = values(args, ["--manifest"])?;
            Asked::Sign {
                manifest: manifest.into(),
            }
        }
        "keygen" => {
            let [private] = values(args, ["--out"])?;
            Asked::Keygen {
                private: private.into(),
            }
        }
        _ => building(std::iter::once(first).chain(args))?,
    })
}

/// The values of exactly these flags, each of them needed.
fn values<const N: usize>(
    mut args: impl Iterator<Item = String>,
    names: [&str; N],
) -> Option<[String; N]> {
    let mut values = names.map(|_| None);
    while let Some(arg) = args.next() {
        let at = names.iter().position(|name| *name == arg)?;
        values[at] = Some(args.next()?);
    }
    let values: Option<Vec<String>> = values.into_iter().collect();
    values?.try_into().ok()
}

fn building(mut args: impl Iterator<Item = String>) -> Option<Asked> {
    let (mut export, mut out, mut generation, mut listeners) = (None, None, None, None);
    let mut additions_to = None;
    let (mut wants_report, mut remove_export) = (false, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--export" => export = Some(PathBuf::from(args.next()?)),
            "--out" => out = Some(PathBuf::from(args.next()?)),
            "--generation" => generation = Some(args.next()?),
            "--listeners" => listeners = Some(PathBuf::from(args.next()?)),
            "--additions-to" => additions_to = Some(PathBuf::from(args.next()?)),
            "--report" => wants_report = true,
            "--remove-export" => remove_export = true,
            _ => return None,
        }
    }
    Some(Asked::Build {
        options: Options {
            export: export?,
            out: out?,
            generation: generation?,
            listeners,
            remove_export,
            additions_to: None,
        },
        additions_to,
        wants_report,
    })
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    let Some(asked) = asked(std::env::args().skip(1)) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match run(asked) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(asked: Asked) -> Result<()> {
    match asked {
        Asked::Build {
            mut options,
            additions_to,
            wants_report,
        } => {
            options.additions_to = additions_to.as_deref().map(Base::read).transpose()?;
            // SQLite sorts in files, which are large and would fill a /tmp that is held in memory.
            if std::env::var_os("SQLITE_TMPDIR").is_none() {
                if let Some(folder) = options.out.parent().filter(|p| !p.as_os_str().is_empty()) {
                    std::env::set_var("SQLITE_TMPDIR", folder);
                }
            }
            let built = build(&options)?;
            if let Some(problem) = built.listeners_problem {
                eprintln!("built without listener counts: {problem}");
            }
            if wants_report {
                println!("{:#}", report(&options.out)?);
            }
        }
        Asked::Pack {
            file,
            out,
            generation,
            source_date,
            additions_to,
        } => {
            let of = additions_to.as_deref();
            let manifest = pack::pack(&file, &out, generation, source_date, of)?;
            let packed = match &manifest.additions {
                Some(additions) => additions.listed(),
                None => manifest.full(),
            };
            eprintln!(
                "{} parts, {} bytes to download, {} bytes installed",
                packed.parts.len(),
                packed.transfer_bytes(),
                packed.file_bytes
            );
        }
        Asked::Withdraw {
            manifest,
            generation,
        } => pack::withdraw(&manifest, generation)?,
        Asked::Sign { manifest } => {
            // Read here and nowhere printed.
            let key = std::env::var(pack::SIGNING_KEY).unwrap_or_default();
            let signature = pack::sign(&manifest, &key)?;
            eprintln!("signed: {}", signature.display());
        }
        Asked::Keygen { private } => {
            println!("{}", pack::keygen(&private)?);
            eprintln!(
                "the private key is in {}, keep it secret",
                private.display()
            );
        }
    }
    Ok(())
}
