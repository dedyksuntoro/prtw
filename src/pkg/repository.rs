//! Repository index support for `prtw-pkg`.
//!
//! A repository is a text index file listing available packages with their
//! download location and SHA-256 checksum. `prtw-pkg` can install a package by
//! name instead of only by archive path:
//!
//! ```text
//! prtw-pkg repo add example /packages/index
//! prtw-pkg repo list
//! prtw-pkg search hello
//! prtw-pkg install hello
//! ```
//!
//! Index format (one record per package, records separated by a blank line):
//!
//! ```text
//! name=hello
//! version=1.0.0
//! description=Example package for prtw-pkg
//! url=file:///packages/hello-1.0.0.prtwpkg
//! sha256=abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789
//!
//! name=other
//! version=2.0.0
//! description=Another package
//! url=/packages/other-2.0.0.prtwpkg
//! ```
//!
//! Only `file://` URLs and local paths are downloadable in v0; `https://` is
//! documented as a future requirement (no HTTP client in the userspace yet).

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::pkg::package;

pub const REPOS_DIR: &str = "repos";

#[derive(Debug, Clone)]
pub struct Repo {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone)]
pub struct IndexEntry {
    pub name: String,
    pub version: String,
    pub description: String,
    pub url: String,
    pub sha256: Option<String>,
}

#[derive(Debug, Default)]
pub struct Repository {
    // package name -> versions, newest first
    pub entries: BTreeMap<String, Vec<IndexEntry>>,
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Directory holding repository configuration, relative to the package database.
pub fn repos_dir(db: &Path) -> PathBuf {
    db.join(REPOS_DIR)
}

/// List configured repositories.
pub fn list_repos(db: &Path) -> io::Result<Vec<Repo>> {
    let dir = repos_dir(db);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut repos = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| invalid("repository file has no name".to_string()))?
            .to_string();
        let url = fs::read_to_string(&path)?
            .lines()
            .next()
            .map(|l| l.trim().to_string())
            .ok_or_else(|| invalid(format!("repository {name} is empty")))?;
        repos.push(Repo { name, url });
    }
    repos.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(repos)
}

/// Add or replace a repository configuration.
pub fn add_repo(db: &Path, name: &str, url: &str) -> io::Result<()> {
    if name.is_empty() || name.starts_with('/') || name.chars().any(|c| ['/', '\\'].contains(&c)) {
        return Err(invalid(format!("invalid repository name: {name}")));
    }
    let dir = repos_dir(db);
    fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    write_atomic(&path, format!("{url}\n").as_bytes())
}

/// Remove a repository configuration.
pub fn remove_repo(db: &Path, name: &str) -> io::Result<()> {
    let path = repos_dir(db).join(name);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Err(invalid(format!("repository {name} is not configured")))
        }
        Err(error) => Err(error),
    }
}

/// Resolve a `file://` URL or local path to a local filesystem path.
fn resolve_url(url: &str) -> io::Result<PathBuf> {
    let stripped = url.strip_prefix("file://").unwrap_or(url);
    Ok(PathBuf::from(stripped))
}

/// Download (copy for local files) a package to a temporary location and
/// return the path. Remote (`https://`) URLs are not yet supported.
pub fn fetch_package(url: &str, target: &Path) -> io::Result<PathBuf> {
    let source = resolve_url(url)?;
    if !source.is_file() {
        return Err(invalid(format!(
            "package source not found: {}",
            source.display()
        )));
    }
    fs::create_dir_all(target.parent().unwrap_or(target))?;
    fs::copy(&source, target)?;
    Ok(target.to_path_buf())
}

/// Parse a single index record from a block of lines.
fn parse_record(lines: &[&str]) -> io::Result<Option<IndexEntry>> {
    let mut name = None;
    let mut version = None;
    let mut description = String::new();
    let mut url = None;
    let mut sha256 = None;

    for line in lines {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(invalid(format!("invalid index line: {line}")));
        };
        match key {
            "name" => name = Some(value.trim().to_string()),
            "version" => version = Some(value.trim().to_string()),
            "description" => description = value.trim().to_string(),
            "url" => url = Some(value.trim().to_string()),
            "sha256" => sha256 = Some(value.trim().to_string()),
            other => return Err(invalid(format!("unknown index field {other}"))),
        }
    }

    let name = match name {
        Some(n) if !n.is_empty() => n,
        _ => return Ok(None),
    };
    let version = match version {
        Some(v) if !v.is_empty() => v,
        _ => return Err(invalid(format!("package {name} is missing version"))),
    };
    let url = match url {
        Some(u) if !u.is_empty() => u,
        _ => return Err(invalid(format!("package {name} is missing url"))),
    };

    Ok(Some(IndexEntry {
        name,
        version,
        description,
        url,
        sha256,
    }))
}

/// Parse an index file into entries.
pub fn parse_index(text: &str) -> io::Result<Vec<IndexEntry>> {
    let mut entries = Vec::new();
    let mut block: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !block.is_empty() {
                if let Some(entry) = parse_record(&block)? {
                    entries.push(entry);
                }
                block.clear();
            }
            continue;
        }
        block.push(line);
    }
    if !block.is_empty() {
        if let Some(entry) = parse_record(&block)? {
            entries.push(entry);
        }
    }
    Ok(entries)
}

/// Load and parse the index for a repository.
pub fn load_index(repo: &Repo) -> io::Result<Vec<IndexEntry>> {
    let path = resolve_url(&repo.url)?;
    let text = fs::read_to_string(&path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            invalid(format!("repository index not found: {}", path.display()))
        } else {
            error
        }
    })?;
    parse_index(&text)
}

/// Load all configured repositories and merge their indexes.
pub fn load_repository(db: &Path) -> io::Result<Repository> {
    let repos = list_repos(db)?;
    let mut entries: BTreeMap<String, Vec<IndexEntry>> = BTreeMap::new();
    for repo in &repos {
        let mut repo_entries = load_index(repo).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("repository {}: {error}", repo.name),
            )
        })?;
        for entry in repo_entries.drain(..) {
            entries.entry(entry.name.clone()).or_default().push(entry);
        }
    }
    for versions in entries.values_mut() {
        versions.sort_by(|a, b| compare_versions(&b.version, &a.version));
    }
    Ok(Repository { entries })
}

/// Compare two version strings ("1.0.0", "2.3.4"). Returns Ordering.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let pa: Vec<&str> = a.split('.').collect();
    let pb: Vec<&str> = b.split('.').collect();
    let len = pa.len().min(pb.len());
    for i in 0..len {
        let va: u64 = pa[i].parse().unwrap_or(0);
        let vb: u64 = pb[i].parse().unwrap_or(0);
        match va.cmp(&vb) {
            Ordering::Equal => {}
            other => return other,
        }
    }
    pa.len().cmp(&pb.len())
}

/// Search entries by substring match on name or description (case-insensitive).
pub fn search<'a>(
    entries: &'a BTreeMap<String, Vec<IndexEntry>>,
    query: &str,
) -> Vec<&'a IndexEntry> {
    let q = query.to_ascii_lowercase();
    let mut found: Vec<&'a IndexEntry> = Vec::new();
    for versions in entries.values() {
        for entry in versions {
            if entry.name.to_ascii_lowercase().contains(&q)
                || entry.description.to_ascii_lowercase().contains(&q)
            {
                found.push(entry);
            }
        }
    }
    found.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then(compare_versions(&b.version, &a.version))
    });
    found
}

/// Find the newest version of a package by name.
pub fn find_package<'a>(
    entries: &'a BTreeMap<String, Vec<IndexEntry>>,
    name: &str,
) -> Option<&'a IndexEntry> {
    entries.get(name).and_then(|versions| versions.first())
}

fn write_atomic(target: &Path, data: &[u8]) -> io::Result<()> {
    let temporary = target.with_file_name(format!(
        ".{}.prtw-tmp-{}",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("repo"),
        std::process::id()
    ));
    fs::write(&temporary, data)?;
    match fs::rename(&temporary, target) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(error)
        }
    }
}

/// A package resolved from the repository, downloaded and ready to install.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ResolvedPackage {
    pub entry: IndexEntry,
    pub archive_path: PathBuf,
}

/// Resolve a package and all its transitive dependencies from the repository.
///
/// Returns packages in dependency order (dependencies first), with no
/// duplicates. Each package archive is downloaded into `temp_dir`. A
/// dependency cycle produces an error.
pub fn resolve_dependencies(
    db: &Path,
    start_name: &str,
    temp_dir: &Path,
) -> io::Result<Vec<ResolvedPackage>> {
    fs::create_dir_all(temp_dir)?;
    let repo = load_repository(db)?;

    let mut visited = BTreeSet::new();
    let mut visiting = BTreeSet::new(); // currently on the DFS stack (cycle detection)
    let mut order: Vec<IndexEntry> = Vec::new();

    visit(
        start_name,
        &repo,
        &mut visited,
        &mut visiting,
        &mut order,
        temp_dir,
    )?;

    let resolved: Vec<ResolvedPackage> = order
        .into_iter()
        .map(|entry| {
            let archive_path = temp_dir.join(format!("{}-{}.prtwpkg", entry.name, entry.version));
            ResolvedPackage {
                entry,
                archive_path,
            }
        })
        .collect();

    Ok(resolved)
}

fn visit(
    name: &str,
    repo: &Repository,
    visited: &mut BTreeSet<String>,
    visiting: &mut BTreeSet<String>,
    order: &mut Vec<IndexEntry>,
    temp_dir: &Path,
) -> io::Result<()> {
    if visited.contains(name) {
        return Ok(());
    }
    if visiting.contains(name) {
        return Err(invalid(format!(
            "dependency cycle detected involving {name}"
        )));
    }
    visiting.insert(name.to_string());

    let entry = find_package(&repo.entries, name)
        .ok_or_else(|| invalid(format!("package {name} not found in any repository")))?;

    let archive_path = temp_dir.join(format!("{}-{}.prtwpkg", entry.name, entry.version));
    fetch_package(&entry.url, &archive_path)?;

    if let Some(expected) = &entry.sha256 {
        let data = fs::read(&archive_path).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("cannot read archive: {error}"),
            )
        })?;
        let actual = crate::pkg::sha256::hex(&crate::pkg::sha256::digest(&data));
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("checksum mismatch for {name}: expected {expected}, got {actual}"),
            ));
        }
    }

    let package = package::load(&archive_path).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("cannot load {name}: {error}"),
        )
    })?;

    for dep in &package.manifest.depends {
        visit(dep, repo, visited, visiting, order, temp_dir)?;
    }

    visiting.remove(name);
    visited.insert(name.to_string());
    order.push(entry.clone());

    Ok(())
}
