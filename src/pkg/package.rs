//! Package creation, installation, removal, and database queries.
//!
//! Installed packages live under `/usr/local`; the database lives under
//! `/var/lib/prtw-pkg/installed`. Both directories are bind-mounted from the
//! persistent ext4 data disk by `prtw-init`.

use crate::pkg::manifest::{self, FileEntry, Manifest};
use crate::pkg::{repository, sha256, tar};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub const DEFAULT_ROOT: &str = "/usr/local";
pub const DEFAULT_DB: &str = "/var/lib/prtw-pkg";
const MANIFEST_NAME: &str = "manifest";
const PAYLOAD_PREFIX: &str = "files/";

#[derive(Debug)]
struct SourceFile {
    relative: String,
    source: PathBuf,
    mode: u32,
}

#[derive(Debug)]
pub struct PayloadFile {
    pub data: Vec<u8>,
}

#[derive(Debug)]
pub struct Package {
    pub manifest: Manifest,
    pub files: BTreeMap<String, PayloadFile>,
}

#[derive(Debug)]
pub struct Created {
    pub manifest: Manifest,
    pub checksum: String,
    pub output: PathBuf,
}

#[derive(Debug)]
pub struct InstallReport {
    pub name: String,
    pub version: String,
    pub files: usize,
}

#[derive(Debug)]
pub struct RemoveReport {
    pub name: String,
    pub removed: usize,
    pub kept: usize,
}

#[derive(Debug)]
pub struct InstalledPackage {
    pub name: String,
    pub version: String,
    pub files: usize,
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn temp_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "prtw-pkg".to_string());
    target.with_file_name(format!(".{name}.prtw-tmp-{}", std::process::id()))
}

fn write_atomic(target: &Path, data: &[u8]) -> io::Result<()> {
    let temporary = temp_path(target);
    fs::write(&temporary, data)?;
    match fs::rename(&temporary, target) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(error)
        }
    }
}

fn collect_files(root: &Path, relative: &Path, out: &mut Vec<SourceFile>) -> io::Result<()> {
    let mut entries = fs::read_dir(root)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let path = entry.path();
        let child = relative.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_files(&path, &child, out)?;
        } else if file_type.is_file() {
            let name = child
                .to_str()
                .ok_or_else(|| invalid(format!("path is not UTF-8: {}", path.display())))?
                .replace('\\', "/");
            if !manifest::valid_relative_path(&name) {
                return Err(invalid(format!("unsupported file path: {name}")));
            }
            let mode = entry.metadata()?.permissions().mode() & 0o7777;
            out.push(SourceFile {
                relative: name,
                source: path,
                mode,
            });
        } else {
            return Err(invalid(format!(
                "unsupported file type (symlinks are not supported): {}",
                path.display()
            )));
        }
    }

    Ok(())
}

/// Pack a source directory (`manifest` + `files/`) into a `.prtwpkg` archive.
/// When `output` is omitted, the archive is named `name-version.prtwpkg` in the
/// current directory.
pub fn create(source: &Path, output: Option<&Path>) -> io::Result<Created> {
    let manifest_text = fs::read_to_string(source.join(MANIFEST_NAME)).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "cannot read {}: {error}",
                source.join(MANIFEST_NAME).display()
            ),
        )
    })?;
    let mut package_manifest = Manifest::parse(&manifest_text)?;

    let payload = source.join("files");
    let mut sources = Vec::new();
    if payload.is_dir() {
        collect_files(&payload, Path::new(""), &mut sources)?;
    } else if payload.exists() {
        return Err(invalid(format!("{} is not a directory", payload.display())));
    }

    let mut entries = Vec::with_capacity(sources.len() + 1);
    let mut files = Vec::with_capacity(sources.len());
    for source_file in &sources {
        let data = fs::read(&source_file.source)?;
        let hash = sha256::hex(&sha256::digest(&data));
        files.push(FileEntry {
            path: source_file.relative.clone(),
            mode: source_file.mode,
            sha256: hash,
        });
        entries.push(tar::Entry {
            path: format!("{PAYLOAD_PREFIX}{}", source_file.relative),
            mode: source_file.mode,
            data,
        });
    }
    package_manifest.files = files;

    entries.insert(
        0,
        tar::Entry {
            path: MANIFEST_NAME.to_string(),
            mode: 0o644,
            data: package_manifest.render().into_bytes(),
        },
    );
    let archive = tar::write(&entries)?;
    let checksum = sha256::hex(&sha256::digest(&archive));
    let output = output.map(Path::to_path_buf).unwrap_or_else(|| {
        PathBuf::from(format!(
            "{}-{}.prtwpkg",
            package_manifest.name, package_manifest.version
        ))
    });

    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    write_atomic(&output, &archive)?;

    let sidecar = PathBuf::from(format!("{}.sha256", output.display()));
    let filename = output
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    write_atomic(&sidecar, format!("{checksum}  {filename}\n").as_bytes())?;

    Ok(Created {
        manifest: package_manifest,
        checksum,
        output,
    })
}

fn verify_sidecar(sidecar: &Path, data: &[u8]) -> io::Result<()> {
    let text = fs::read_to_string(sidecar)?;
    let expected = text
        .split_whitespace()
        .next()
        .ok_or_else(|| invalid(format!("empty checksum file: {}", sidecar.display())))?;
    let actual = sha256::hex(&sha256::digest(data));
    if !expected.eq_ignore_ascii_case(&actual) {
        return Err(invalid(format!(
            "package checksum mismatch: expected {expected}, got {actual}"
        )));
    }
    Ok(())
}

/// Read and verify a package archive. When `<package>.sha256` exists next to
/// the archive, the archive itself is checked too.
pub fn load(path: &Path) -> io::Result<Package> {
    let data = fs::read(path)?;
    let sidecar = PathBuf::from(format!("{}.sha256", path.display()));
    if sidecar.is_file() {
        verify_sidecar(&sidecar, &data)?;
    }

    let entries = tar::read(&data)?;
    let mut manifest_data = None;
    let mut files = BTreeMap::new();

    for entry in entries {
        if entry.path == MANIFEST_NAME {
            if manifest_data.is_some() {
                return Err(invalid(
                    "package contains more than one manifest".to_string(),
                ));
            }
            manifest_data = Some(entry.data);
            continue;
        }

        let Some(relative) = entry.path.strip_prefix(PAYLOAD_PREFIX) else {
            return Err(invalid(format!(
                "unexpected archive member: {}",
                entry.path
            )));
        };
        if !manifest::valid_relative_path(relative) {
            return Err(invalid(format!("unsafe package path: {relative}")));
        }
        if files
            .insert(relative.to_string(), PayloadFile { data: entry.data })
            .is_some()
        {
            return Err(invalid(format!("duplicate package path: {relative}")));
        }
    }

    let manifest_data =
        manifest_data.ok_or_else(|| invalid("package does not contain a manifest".to_string()))?;
    let manifest_text = String::from_utf8(manifest_data)
        .map_err(|_| invalid("package manifest is not valid UTF-8".to_string()))?;
    let package_manifest = Manifest::parse(&manifest_text)?;

    for file in &package_manifest.files {
        let Some(payload) = files.get(&file.path) else {
            return Err(invalid(format!(
                "manifest lists a missing file: {}",
                file.path
            )));
        };
        let actual = sha256::hex(&sha256::digest(&payload.data));
        if actual != file.sha256 {
            return Err(invalid(format!(
                "checksum mismatch for {}: expected {}, got {}",
                file.path, file.sha256, actual
            )));
        }
    }

    if files.len() != package_manifest.files.len() {
        return Err(invalid(
            "package contains files that are not listed in its manifest".to_string(),
        ));
    }

    Ok(Package {
        manifest: package_manifest,
        files,
    })
}

fn install_files(package: &Package, root: &Path, written: &mut Vec<PathBuf>) -> io::Result<()> {
    for file in &package.manifest.files {
        let payload = package
            .files
            .get(&file.path)
            .ok_or_else(|| invalid(format!("missing payload: {}", file.path)))?;
        let target = root.join(&file.path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let temporary = temp_path(&target);
        let result = fs::write(&temporary, &payload.data)
            .and_then(|()| fs::set_permissions(&temporary, fs::Permissions::from_mode(file.mode)))
            .and_then(|()| fs::rename(&temporary, &target));
        if let Err(error) = result {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
        written.push(target);
    }
    Ok(())
}

fn rollback(written: &[PathBuf]) {
    for target in written.iter().rev() {
        let _ = fs::remove_file(target);
    }
}

/// Install a package into `root`, recording its files in `db`.
pub fn install(path: &Path, root: &Path, db: &Path) -> io::Result<InstallReport> {
    let package = load(path)?;
    fs::create_dir_all(root)?;
    let installed_dir = db.join("installed");
    fs::create_dir_all(&installed_dir)?;

    let name = &package.manifest.name;
    let files_db = installed_dir.join(format!("{name}.files"));
    let manifest_db = installed_dir.join(format!("{name}.manifest"));
    if files_db.exists() || manifest_db.exists() {
        return Err(invalid(format!("package {name} is already installed")));
    }

    for file in &package.manifest.files {
        let target = root.join(&file.path);
        if target.is_dir() {
            return Err(invalid(format!(
                "cannot install {}: destination is a directory",
                target.display()
            )));
        }
    }

    let mut written = Vec::new();
    if let Err(error) = install_files(&package, root, &mut written) {
        rollback(&written);
        return Err(error);
    }

    let mut database = String::new();
    for file in &package.manifest.files {
        database.push_str(&format!(
            "{} {:04o} {}\n",
            file.sha256, file.mode, file.path
        ));
    }

    let database_result = write_atomic(&manifest_db, package.manifest.render().as_bytes())
        .and_then(|()| write_atomic(&files_db, database.as_bytes()));
    if let Err(error) = database_result {
        rollback(&written);
        let _ = fs::remove_file(&manifest_db);
        let _ = fs::remove_file(&files_db);
        return Err(error);
    }

    Ok(InstallReport {
        name: package.manifest.name.clone(),
        version: package.manifest.version.clone(),
        files: package.manifest.files.len(),
    })
}

fn hash_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = sha256::Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(sha256::hex(&hasher.finish()))
}

fn parse_files_db(text: &str) -> io::Result<Vec<(String, u32, String)>> {
    let mut entries = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut fields = line.split_whitespace();
        let hash = fields
            .next()
            .ok_or_else(|| invalid(format!("database line {} is incomplete", number + 1)))?;
        let mode = fields
            .next()
            .ok_or_else(|| invalid(format!("database line {} is incomplete", number + 1)))?;
        let path = fields
            .next()
            .ok_or_else(|| invalid(format!("database line {} is incomplete", number + 1)))?;
        if fields.next().is_some() || hash.len() != 64 || !manifest::valid_relative_path(path) {
            return Err(invalid(format!("database line {} is invalid", number + 1)));
        }
        let mode = u32::from_str_radix(mode, 8)
            .map_err(|_| invalid(format!("database line {} has an invalid mode", number + 1)))?;
        entries.push((hash.to_string(), mode, path.to_string()));
    }
    Ok(entries)
}

fn remove_empty_parents(start: &Path, root: &Path) {
    let mut current = start;
    while current.starts_with(root) && current != root {
        if fs::remove_dir(current).is_err() {
            break;
        }
        match current.parent() {
            Some(parent) => current = parent,
            None => break,
        }
    }
}

/// Remove an installed package. Files changed since installation are kept.
pub fn remove(name: &str, root: &Path, db: &Path) -> io::Result<RemoveReport> {
    if !manifest::valid_name(name) {
        return Err(invalid(format!("invalid package name: {name}")));
    }

    let installed_dir = db.join("installed");
    let files_db = installed_dir.join(format!("{name}.files"));
    let manifest_db = installed_dir.join(format!("{name}.manifest"));
    let text = fs::read_to_string(&files_db).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            invalid(format!("package {name} is not installed"))
        } else {
            error
        }
    })?;
    let entries = parse_files_db(&text)?;

    let mut removed = 0usize;
    let mut kept = 0usize;
    let mut directories = BTreeSet::new();

    for (hash, _mode, relative) in entries {
        let target = root.join(&relative);
        match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.is_file() => {
                let actual = hash_file(&target)?;
                if actual.eq_ignore_ascii_case(&hash) {
                    fs::remove_file(&target)?;
                    removed += 1;
                    if let Some(parent) = target.parent() {
                        directories.insert(parent.to_path_buf());
                    }
                } else {
                    eprintln!("prtw-pkg: warning: {relative} was modified, keeping it");
                    kept += 1;
                }
            }
            Ok(_) => {
                eprintln!("prtw-pkg: warning: {relative} is not a regular file, keeping it");
                kept += 1;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                kept += 1;
            }
            Err(error) => return Err(error),
        }
    }

    let mut directories: Vec<_> = directories.into_iter().collect();
    directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for directory in directories {
        remove_empty_parents(&directory, root);
    }

    match fs::remove_file(&manifest_db) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    fs::remove_file(&files_db)?;

    Ok(RemoveReport {
        name: name.to_string(),
        removed,
        kept,
    })
}

/// List installed packages, sorted by name.
pub fn list(db: &Path) -> io::Result<Vec<InstalledPackage>> {
    let installed_dir = db.join("installed");
    let entries = match fs::read_dir(&installed_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };

    let mut packages = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("manifest") {
            continue;
        }
        let text = fs::read_to_string(&path)?;
        let fallback_name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "unknown".to_string());
        match Manifest::parse(&text) {
            Ok(manifest) => packages.push(InstalledPackage {
                name: manifest.name,
                version: manifest.version,
                files: manifest.files.len(),
            }),
            Err(error) => packages.push(InstalledPackage {
                name: fallback_name,
                version: format!("unreadable ({error})"),
                files: 0,
            }),
        }
    }

    packages.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(packages)
}

/// Paths belonging to an installed package.
pub fn installed_files(name: &str, db: &Path) -> io::Result<Vec<String>> {
    if !manifest::valid_name(name) {
        return Err(invalid(format!("invalid package name: {name}")));
    }
    let files_db = db.join("installed").join(format!("{name}.files"));
    let text = fs::read_to_string(&files_db).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            invalid(format!("package {name} is not installed"))
        } else {
            error
        }
    })?;
    Ok(parse_files_db(&text)?
        .into_iter()
        .map(|(_, _, path)| path)
        .collect())
}

/// Upgrade an installed package to the newest version available in the
/// repository. Removes the old version first, then installs the new one with
/// all its dependencies.
pub fn upgrade(name: &str, root: &Path, db: &Path) -> io::Result<InstallReport> {
    // Confirm the package is currently installed.
    let installed = list(db).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("cannot read database: {error}"),
        )
    })?;
    let installed_version = installed
        .iter()
        .find(|p| p.name == name)
        .map(|p| p.version.as_str())
        .ok_or_else(|| invalid(format!("package {name} is not installed")))?;

    // Find the newest version available in the repository.
    let repo = repository::load_repository(db).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("cannot load repository: {error}"),
        )
    })?;
    let entry = repository::find_package(&repo.entries, name)
        .ok_or_else(|| invalid(format!("package {name} not found in any repository")))?;

    if repository::compare_versions(installed_version, &entry.version) != Ordering::Less {
        return Err(invalid(format!(
            "package {name} is already at version {installed_version} (repository has {})",
            entry.version
        )));
    }

    // Remove the old version (keeping locally modified files), then install
    // the new version with all its dependencies.
    remove(name, root, db).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("cannot remove old {name}: {error}"),
        )
    })?;

    let tmp = db.join("downloads");
    fs::create_dir_all(&tmp).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("cannot create download dir: {error}"),
        )
    })?;

    let resolved = repository::resolve_dependencies(db, name, &tmp)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("{error}")))?;

    let mut reports = Vec::new();
    for resolved_pkg in &resolved {
        match install(&resolved_pkg.archive_path, root, db) {
            Ok(report) => reports.push(report),
            Err(error) => {
                if error.to_string().contains("already installed") {
                    continue;
                }
                return Err(error);
            }
        }
    }

    reports
        .into_iter()
        .find(|report| report.name == name)
        .ok_or_else(|| invalid(format!("package {name} could not be installed")))
}
