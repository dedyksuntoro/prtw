//! `prtw-pkg`: the PRTW package manager.
//!
//! Packages are plain tar archives containing a manifest and a `files/` tree.
//! Every payload file is checked against the SHA-256 recorded in the manifest
//! before anything is written to disk. Installed files and their checksums are
//! recorded in `/var/lib/prtw-pkg/installed`, which makes removal reversible.

#[path = "../pkg/mod.rs"]
mod pkg;

use pkg::package::{self, DEFAULT_DB, DEFAULT_ROOT};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
prtw-pkg - PRTW package manager

Usage:
  prtw-pkg install <package.prtwpkg> [--root DIR] [--db DIR]
  prtw-pkg remove <name> [--root DIR] [--db DIR]
  prtw-pkg list [--db DIR]
  prtw-pkg files <name> [--db DIR]
  prtw-pkg info <package.prtwpkg>
  prtw-pkg verify <package.prtwpkg>
  prtw-pkg pack <source-dir> [-o <package.prtwpkg>]

Options:
  --root DIR      installation prefix (default: /usr/local)
  --db DIR        package database (default: /var/lib/prtw-pkg)
  -o, --output F  output archive for pack
  -h, --help      show this help
  -V, --version   show the package manager version

A package source directory contains:
  manifest        name, version, description
  files/          payload, installed below the install prefix

The archive checksum is written next to the package as <package>.sha256.
";

#[derive(Debug)]
struct Options {
    root: PathBuf,
    db: PathBuf,
    output: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            root: PathBuf::from(DEFAULT_ROOT),
            db: PathBuf::from(DEFAULT_DB),
            output: None,
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("prtw-pkg: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        print!("{USAGE}");
        return Ok(());
    }

    let command = args[0].as_str();
    let mut options = Options::default();
    let mut positional = Vec::new();
    let mut index = 1;

    while index < args.len() {
        match args[index].as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!("prtw-pkg {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--root" => options.root = PathBuf::from(take_value(&args, &mut index, "--root")?),
            "--db" => options.db = PathBuf::from(take_value(&args, &mut index, "--db")?),
            "-o" | "--output" => {
                options.output = Some(PathBuf::from(take_value(&args, &mut index, "--output")?))
            }
            value if value.starts_with('-') => return Err(format!("unknown option: {value}")),
            value => positional.push(value.to_string()),
        }
        index += 1;
    }

    match command {
        "pack" => pack(&positional, &options),
        "install" => install(&positional, &options),
        "remove" | "uninstall" => remove(&positional, &options),
        "list" | "installed" => list(&options),
        "files" => files(&positional, &options),
        "info" => info(&positional),
        "verify" | "check" => verify(&positional),
        "help" => {
            print!("{USAGE}");
            Ok(())
        }
        other => Err(format!("unknown command: {other} (try --help)")),
    }
}

fn take_value(args: &[String], index: &mut usize, option: &str) -> Result<String, String> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| format!("{option} requires a value"))
}

fn argument<'a>(positional: &'a [String], index: usize, what: &str) -> Result<&'a str, String> {
    positional
        .get(index)
        .map(String::as_str)
        .ok_or_else(|| what.to_string())
}

fn pack(positional: &[String], options: &Options) -> Result<(), String> {
    let source = Path::new(argument(
        positional,
        0,
        "usage: prtw-pkg pack <source-dir> [-o FILE]",
    )?);
    let output = options
        .output
        .as_deref()
        .or_else(|| positional.get(1).map(Path::new));
    let created =
        package::create(source, output).map_err(|error| format!("pack failed: {error}"))?;
    println!(
        "created {} ({} {}, {} files)",
        created.output.display(),
        created.manifest.name,
        created.manifest.version,
        created.manifest.files.len()
    );
    println!("sha256 {}", created.checksum);
    Ok(())
}

fn install(positional: &[String], options: &Options) -> Result<(), String> {
    let path = argument(
        positional,
        0,
        "usage: prtw-pkg install <package.prtwpkg> [--root DIR] [--db DIR]",
    )?;
    if options.root == Path::new(DEFAULT_ROOT) && !is_mounted(DEFAULT_ROOT) {
        eprintln!(
            "prtw-pkg: warning: {DEFAULT_ROOT} is not on the persistent data disk; \
             installed files will disappear on reboot"
        );
    }
    let report = package::install(Path::new(path), &options.root, &options.db)
        .map_err(|error| format!("install failed: {error}"))?;
    println!(
        "installed {} {} ({} files) into {}",
        report.name,
        report.version,
        report.files,
        options.root.display()
    );
    Ok(())
}

fn remove(positional: &[String], options: &Options) -> Result<(), String> {
    let name = argument(
        positional,
        0,
        "usage: prtw-pkg remove <name> [--root DIR] [--db DIR]",
    )?;
    let report = package::remove(name, &options.root, &options.db)
        .map_err(|error| format!("remove failed: {error}"))?;
    println!(
        "removed {} ({} files removed, {} kept)",
        report.name, report.removed, report.kept
    );
    Ok(())
}

fn list(options: &Options) -> Result<(), String> {
    let packages =
        package::list(&options.db).map_err(|error| format!("cannot read database: {error}"))?;
    if packages.is_empty() {
        println!("no packages installed");
        return Ok(());
    }
    println!("{:<24} {:<16} FILES", "NAME", "VERSION");
    for package in packages {
        println!(
            "{:<24} {:<16} {}",
            package.name, package.version, package.files
        );
    }
    Ok(())
}

fn files(positional: &[String], options: &Options) -> Result<(), String> {
    let name = argument(positional, 0, "usage: prtw-pkg files <name> [--db DIR]")?;
    let paths = package::installed_files(name, &options.db)
        .map_err(|error| format!("cannot list files: {error}"))?;
    for path in paths {
        println!("{path}");
    }
    Ok(())
}

fn info(positional: &[String]) -> Result<(), String> {
    let path = argument(positional, 0, "usage: prtw-pkg info <package.prtwpkg>")?;
    let package =
        package::load(Path::new(path)).map_err(|error| format!("cannot read package: {error}"))?;
    println!("name:        {}", package.manifest.name);
    println!("version:     {}", package.manifest.version);
    println!("description: {}", package.manifest.description);
    println!("files:       {}", package.manifest.files.len());
    for file in &package.manifest.files {
        println!("  {:04o} {}", file.mode, file.path);
    }
    Ok(())
}

fn verify(positional: &[String]) -> Result<(), String> {
    let path = argument(positional, 0, "usage: prtw-pkg verify <package.prtwpkg>")?;
    let package =
        package::load(Path::new(path)).map_err(|error| format!("verification failed: {error}"))?;
    println!(
        "ok: {} {} ({} files)",
        package.manifest.name,
        package.manifest.version,
        package.manifest.files.len()
    );
    Ok(())
}

/// Check /proc/mounts for a mount point. Used only for the persistent-storage
/// warning; a missing /proc simply skips the check.
fn is_mounted(path: &str) -> bool {
    let Ok(mounts) = fs::read_to_string("/proc/mounts") else {
        return true;
    };
    mounts.lines().any(|line| {
        line.split_whitespace()
            .nth(1)
            .map(|mountpoint| mountpoint == path)
            .unwrap_or(false)
    })
}
