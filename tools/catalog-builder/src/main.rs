use std::path::PathBuf;
use std::process::ExitCode;

use catalog_builder::{build, report, Options};

const USAGE: &str = "usage: catalog-builder --export <folder> --out <file> --generation <name>
                       [--listeners <file>] [--report]

  --export      what mbdump.tar.bz2 unpacks to
  --generation  the name of the export and a number, like 20261230-002619-1
  --listeners   lines of an MBID, a tab and a number of listeners
  --report      print the bytes of each table and index as JSON";

struct Asked {
    options: Options,
    wants_report: bool,
}

fn asked(mut args: impl Iterator<Item = String>) -> Option<Asked> {
    let (mut export, mut out, mut generation, mut listeners) = (None, None, None, None);
    let mut wants_report = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--export" => export = Some(PathBuf::from(args.next()?)),
            "--out" => out = Some(PathBuf::from(args.next()?)),
            "--generation" => generation = Some(args.next()?),
            "--listeners" => listeners = Some(PathBuf::from(args.next()?)),
            "--report" => wants_report = true,
            _ => return None,
        }
    }
    Some(Asked {
        options: Options {
            export: export?,
            out: out?,
            generation: generation?,
            listeners,
        },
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
    // SQLite sorts in files, which are large and would fill a /tmp that is held in memory.
    if std::env::var_os("SQLITE_TMPDIR").is_none() {
        if let Some(folder) = asked
            .options
            .out
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
        {
            std::env::set_var("SQLITE_TMPDIR", folder);
        }
    }
    let result = build(&asked.options).and_then(|built| {
        if let Some(problem) = built.listeners_problem {
            eprintln!("built without listener counts: {problem}");
        }
        if asked.wants_report {
            println!("{:#}", report(&asked.options.out)?);
        }
        Ok(())
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
