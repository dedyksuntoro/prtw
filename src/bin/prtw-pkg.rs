//! `prtw-pkg`: the PRTW package manager.
//!
//! Packages are plain tar archives containing a manifest and a `files/` tree.
//! Every payload file is checked against the SHA-256 recorded in the manifest
//! before anything is written to disk. Installed files and their checksums are
//! recorded in `/var/lib/prtw-pkg/installed`, which makes removal reversible.

#[path = "../pkg/mod.rs"]
mod pkg;

use pkg::keystore;
use pkg::package::{self, DEFAULT_DB, DEFAULT_ROOT};
use pkg::repository;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
prtw-pkg - PRTW package manager

Usage:
  prtw-pkg install <name> [--root DIR] [--db DIR]
                          install a package by name from a configured repository
  prtw-pkg install <package.prtwpkg> [--root DIR] [--db DIR]
                          verify and install an archive below the install prefix
  prtw-pkg remove <name> [--root DIR] [--db DIR]
                          remove recorded files; keep modified ones
  prtw-pkg list [--db DIR]                          list installed packages
  prtw-pkg files <name> [--db DIR]                  list the files of an installed package
  prtw-pkg info <package.prtwpkg>                   show a package manifest
  prtw-pkg verify <package.prtwpkg> [--sig <package.sig>] verify the archive and payload checksums
  prtw-pkg pack <source-dir> [-o <package.prtwpkg>] create an archive from a source directory
  prtw-pkg upgrade <name> [--root DIR] [--db DIR]
                          upgrade an installed package to the newest available version
  prtw-pkg search <query> [--db DIR]                search configured repositories
  prtw-pkg repo add <name> <url> [--db DIR]         add or replace a repository
  prtw-pkg repo list [--db DIR]                     list configured repositories
  prtw-pkg repo remove <name> [--db DIR]            remove a repository
  prtw-pkg trust add <name> <pubkey-hex> [--db DIR] add or replace a trusted public key
  prtw-pkg trust list [--db DIR]                    list trusted public keys
  prtw-pkg trust remove <name> [--db DIR]           remove a trusted public key

Options:
  --root DIR      installation prefix (default: /usr/local)
  --db DIR        package database (default: /var/lib/prtw-pkg)
  -o, --output F  output archive for pack
  --sig F         signature file for verify/install
  -h, --help      show this help
  -V, --version   show the package manager version

A package source directory contains:
  manifest        name, version, description[, depends=...]
  files/          payload, installed below the install prefix

A repository index lists packages with name, version, url, and sha256.
The archive checksum is written next to the package as <package>.sha256.
A package signature is written next to the package as <package>.sig:
  <key-name>
  <64-hex-signature>
";

#[derive(Debug)]
struct Options {
    root: PathBuf,
    db: PathBuf,
    output: Option<PathBuf>,
    signature: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            root: PathBuf::from(DEFAULT_ROOT),
            db: PathBuf::from(DEFAULT_DB),
            output: None,
            signature: None,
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
            "--sig" => {
                options.signature = Some(PathBuf::from(take_value(&args, &mut index, "--sig")?))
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
        "verify" | "check" => verify(&positional, &options),
        "search" => search(&positional, &options),
        "repo" => repo(&positional, &options),
        "upgrade" => upgrade(&positional, &options),
        "trust" => trust(&positional, &options),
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
    let ident = argument(
        positional,
        0,
        "usage: prtw-pkg install <name|package.prtwpkg> [--root DIR] [--db DIR] [--sig FILE]",
    )?;
    if options.root == Path::new(DEFAULT_ROOT) && !is_mounted(DEFAULT_ROOT) {
        eprintln!(
            "prtw-pkg: warning: {DEFAULT_ROOT} is not on the persistent data disk; \
             installed files will disappear on reboot"
        );
    }
    let report = if Path::new(ident).exists() {
        if let Some(sig) = &options.signature {
            verify_signature_file(Path::new(ident), sig, &options.db)
                .map_err(|error| format!("signature verification failed: {error}"))?;
        }
        package::install(Path::new(ident), &options.root, &options.db)
            .map_err(|error| format!("install failed: {error}"))?
    } else {
        install_by_name(
            ident,
            &options.root,
            &options.db,
            options.signature.as_deref(),
        )?
    };
    println!(
        "installed {} {} ({} files) into {}",
        report.name,
        report.version,
        report.files,
        options.root.display()
    );
    Ok(())
}

fn install_by_name(
    name: &str,
    root: &Path,
    db: &Path,
    signature: Option<&Path>,
) -> Result<package::InstallReport, String> {
    let tmp = db.join("downloads");
    fs::create_dir_all(&tmp).map_err(|error| format!("cannot create download dir: {error}"))?;

    // Resolve the package and all its transitive dependencies (dependencies
    // first), downloading each archive into the temporary directory.
    let resolved =
        repository::resolve_dependencies(db, name, &tmp).map_err(|error| format!("{error}"))?;

    // If a signature file was given, verify every downloaded archive against it.
    if let Some(sig) = signature {
        for resolved_pkg in &resolved {
            verify_signature_file(&resolved_pkg.archive_path, sig, db).map_err(|error| {
                format!(
                    "signature verification failed for {}: {error}",
                    resolved_pkg.entry.name
                )
            })?;
        }
    }

    // Install every package in order. A dependency that is already installed is
    // skipped; the requested package itself must not be already installed.
    let mut reports = Vec::new();
    for resolved_pkg in &resolved {
        match package::install(&resolved_pkg.archive_path, root, db) {
            Ok(report) => reports.push(report),
            Err(error) => {
                if error.to_string().contains("already installed") {
                    continue;
                }
                return Err(format!("install failed: {error}"));
            }
        }
    }

    // Return the report for the requested package (last one with a matching
    // name in dependency order).
    reports
        .into_iter()
        .find(|report| report.name == name)
        .ok_or_else(|| format!("package {name} could not be installed"))
}

/// Verify a local package archive against a `.sig` signature file using a
/// trusted key from the package database.
fn verify_signature_file(
    archive_path: &Path,
    signature_path: &Path,
    db: &Path,
) -> Result<(), String> {
    keystore::verify_signature(db, archive_path, signature_path).map_err(|error| error.to_string())
}

fn upgrade(positional: &[String], options: &Options) -> Result<(), String> {
    let name = argument(
        positional,
        0,
        "usage: prtw-pkg upgrade <name> [--root DIR] [--db DIR]",
    )?;
    let report =
        package::upgrade(name, &options.root, &options.db).map_err(|error| error.to_string())?;
    println!(
        "upgraded {} to {} ({} files) into {}",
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

fn verify(positional: &[String], options: &Options) -> Result<(), String> {
    let path = argument(
        positional,
        0,
        "usage: prtw-pkg verify <package.prtwpkg> [--sig FILE]",
    )?;
    let package =
        package::load(Path::new(path)).map_err(|error| format!("verification failed: {error}"))?;
    println!(
        "ok: {} {} ({} files)",
        package.manifest.name,
        package.manifest.version,
        package.manifest.files.len()
    );
    if let Some(sig) = &options.signature {
        verify_signature_file(Path::new(path), sig, &options.db)
            .map_err(|error| format!("signature verification failed: {error}"))?;
        println!("signature ok: {path} (key from {})", sig.display());
    }
    Ok(())
}

fn search(positional: &[String], options: &Options) -> Result<(), String> {
    let query = argument(positional, 0, "usage: prtw-pkg search <query> [--db DIR]")?;
    let repo = repository::load_repository(&options.db)
        .map_err(|error| format!("cannot load repository: {error}"))?;
    let results = repository::search(&repo.entries, query);
    if results.is_empty() {
        println!("no packages matching {query}");
        return Ok(());
    }
    println!("{:<24} {:<16} DESCRIPTION", "NAME", "VERSION");
    for entry in results {
        println!(
            "{:<24} {:<16} {}",
            entry.name, entry.version, entry.description
        );
    }
    Ok(())
}

fn repo(positional: &[String], options: &Options) -> Result<(), String> {
    let sub = positional.first().map(String::as_str).ok_or_else(|| {
        "usage: prtw-pkg repo add <name> <url> | repo list | repo remove <name>".to_string()
    })?;
    match sub {
        "add" => {
            let name = argument(
                positional,
                1,
                "usage: prtw-pkg repo add <name> <url> [--db DIR]",
            )?;
            let url = argument(
                positional,
                2,
                "usage: prtw-pkg repo add <name> <url> [--db DIR]",
            )?;
            repository::add_repo(&options.db, name, url)
                .map_err(|error| format!("cannot add repository: {error}"))?;
            println!("added repository {name} ({url})");
        }
        "list" => {
            let repos = repository::list_repos(&options.db)
                .map_err(|error| format!("cannot list repositories: {error}"))?;
            if repos.is_empty() {
                println!("no repositories configured");
            } else {
                println!("{:<20} URL", "NAME");
                for repo in repos {
                    println!("{:<20} {}", repo.name, repo.url);
                }
            }
        }
        "remove" => {
            let name = argument(
                positional,
                1,
                "usage: prtw-pkg repo remove <name> [--db DIR]",
            )?;
            repository::remove_repo(&options.db, name)
                .map_err(|error| format!("cannot remove repository: {error}"))?;
            println!("removed repository {name}");
        }
        other => return Err(format!("unknown repo command: {other}")),
    }
    Ok(())
}

fn trust(positional: &[String], options: &Options) -> Result<(), String> {
    let sub = positional.first().map(String::as_str).ok_or_else(|| {
        "usage: prtw-pkg trust add <name> <pubkey-hex> | trust list | trust remove <name>"
            .to_string()
    })?;
    match sub {
        "add" => {
            let name = argument(
                positional,
                1,
                "usage: prtw-pkg trust add <name> <pubkey-hex> [--db DIR]",
            )?;
            let pubkey = argument(
                positional,
                2,
                "usage: prtw-pkg trust add <name> <pubkey-hex> [--db DIR]",
            )?;
            keystore::add_trusted_key(&options.db, name, pubkey)
                .map_err(|error| format!("cannot add trusted key: {error}"))?;
            println!("added trusted key {name}");
        }
        "list" => {
            let keys = keystore::list_trusted_keys(&options.db)
                .map_err(|error| format!("cannot list trusted keys: {error}"))?;
            if keys.is_empty() {
                println!("no trusted keys configured");
            } else {
                println!("{:<20}", "KEY NAME");
                for key in keys {
                    println!("{:<20}", key);
                }
            }
        }
        "remove" => {
            let name = argument(
                positional,
                1,
                "usage: prtw-pkg trust remove <name> [--db DIR]",
            )?;
            keystore::remove_trusted_key(&options.db, name)
                .map_err(|error| format!("cannot remove trusted key: {error}"))?;
            println!("removed trusted key {name}");
        }
        other => return Err(format!("unknown trust command: {other}")),
    }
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
