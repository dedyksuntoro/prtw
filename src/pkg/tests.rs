//! Integration-style tests for the package machinery.
//! These run with `cargo test --release` and only use temporary directories,
//! so they are safe to run on any machine.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::pkg::keystore;
use crate::pkg::manifest::Manifest;
use crate::pkg::package::{self, DEFAULT_DB, DEFAULT_ROOT};
use crate::pkg::repository;
use crate::pkg::sha256;
use crate::pkg::tar::{self, Entry};

fn temp_dir(name: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!(
        "prtw-pkg-test-{}-{}-{}",
        name,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, content: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn payload_hash(data: &[u8]) -> String {
    sha256::hex(&sha256::digest(data))
}

/// Build a package source directory under `root` and return its path.
fn make_source(root: &Path, name: &str, version: &str, files: &[(&str, u32, &[u8])]) -> PathBuf {
    let dir = root.join(format!("pkg-{name}"));
    fs::create_dir_all(dir.join("files")).unwrap();
    let mut manifest =
        format!("format=prtw-pkg-1\nname={name}\nversion={version}\ndescription=test package\n\n");
    for (path, mode, data) in files {
        write(&dir.join("files").join(path), data);
        manifest.push_str(&format!(
            "file {:04o} {} {}\n",
            mode,
            payload_hash(data),
            path
        ));
    }
    write(&dir.join("manifest"), manifest.as_bytes());
    dir
}

#[test]
fn tar_round_trip_preserves_paths_modes_and_data() {
    let dir = temp_dir("tar-round-trip");
    let entries = vec![
        Entry {
            path: "manifest".to_string(),
            mode: 0o644,
            data: b"format=prtw-pkg-1\nname=hello\n".to_vec(),
        },
        Entry {
            path: "files/bin/hello".to_string(),
            mode: 0o755,
            data: b"echo hi\n".to_vec(),
        },
        Entry {
            path: "files/share/doc/hello/README".to_string(),
            mode: 0o644,
            data: b"hello docs\n".to_vec(),
        },
    ];
    let archive = tar::write(&entries).unwrap();
    let read_back = tar::read(&archive).unwrap();
    assert_eq!(read_back.len(), 3);
    assert_eq!(read_back[0].path, "manifest");
    assert_eq!(read_back[0].mode, 0o644);
    assert_eq!(read_back[0].data, b"format=prtw-pkg-1\nname=hello\n");
    assert_eq!(read_back[1].path, "files/bin/hello");
    assert_eq!(read_back[1].mode, 0o755);
    assert_eq!(read_back[1].data, b"echo hi\n");
    assert_eq!(read_back[2].path, "files/share/doc/hello/README");
    assert_eq!(read_back[2].mode, 0o644);
    assert_eq!(read_back[2].data, b"hello docs\n");

    // Deterministic output for identical input.
    assert_eq!(tar::write(&entries).unwrap(), archive);
}

#[test]
fn tar_rejects_unsafe_paths() {
    let dir = temp_dir("tar-unsafe");
    let entries = vec![Entry {
        path: "../etc/passwd".to_string(),
        mode: 0o644,
        data: b"x\n".to_vec(),
    }];
    assert!(tar::write(&entries).is_err());

    let entries = vec![Entry {
        path: "files/./bin/hello".to_string(),
        mode: 0o755,
        data: b"x\n".to_vec(),
    }];
    assert!(tar::write(&entries).is_err());
}

#[test]
fn manifest_parse_accepts_valid_and_rejects_invalid() {
    let valid = "format=prtw-pkg-1\nname=hello\nversion=1.0.0\ndescription=test\n\nfile 0755 abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789 bin/hello\n";
    let m = Manifest::parse(valid).unwrap();
    assert_eq!(m.name, "hello");
    assert_eq!(m.version, "1.0.0");
    assert_eq!(m.files.len(), 1);
    assert_eq!(m.files[0].path, "bin/hello");

    // Missing name.
    assert!(Manifest::parse("format=prtw-pkg-1\nversion=1.0.0\n").is_err());
    // Missing version.
    assert!(Manifest::parse("format=prtw-pkg-1\nname=hello\n").is_err());
    // Bad format value.
    assert!(Manifest::parse("format=other\nname=hello\nversion=1.0.0\n").is_err());
    // Invalid SHA-256 length.
    assert!(Manifest::parse(
        "format=prtw-pkg-1\nname=hello\nversion=1.0.0\nfile 0755 short bin/hello\n"
    )
    .is_err());
    // Duplicate file.
    let dup = "format=prtw-pkg-1\nname=hello\nversion=1.0.0\nfile 0755 abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789 bin/hello\nfile 0644 abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789 bin/hello\n";
    assert!(Manifest::parse(dup).is_err());
    // Unsafe path.
    assert!(Manifest::parse("format=prtw-pkg-1\nname=hello\nversion=1.0.0\nfile 0644 abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789 ../bin/hello\n").is_err());
}

#[test]
fn manifest_render_then_parse_round_trips() {
    let mut manifest = Manifest {
        name: "hello".to_string(),
        version: "1.0.0".to_string(),
        description: "hello, world".to_string(),
        depends: vec![],
        files: vec![
            crate::pkg::manifest::FileEntry {
                path: "bin/hello".to_string(),
                mode: 0o755,
                sha256: "0".repeat(64),
            },
            crate::pkg::manifest::FileEntry {
                path: "share/doc/hello/README".to_string(),
                mode: 0o644,
                sha256: "f".repeat(64),
            },
        ],
    };
    let rendered = manifest.render();
    let again = Manifest::parse(&rendered).unwrap();
    assert_eq!(again.name, manifest.name);
    assert_eq!(again.version, manifest.version);
    assert_eq!(again.description, manifest.description);
    assert_eq!(again.files.len(), 2);
    assert_eq!(again.files[0].path, "bin/hello");
    assert_eq!(again.files[1].path, "share/doc/hello/README");
}

#[test]
fn pack_creates_archive_and_sidecar() {
    let root = temp_dir("pack");
    let source = make_source(
        &root,
        "hello",
        "1.0.0",
        &[
            ("bin/hello", 0o755, b"echo hello\n"),
            ("share/doc/hello/README", 0o644, b"docs\n"),
        ],
    );
    let output = root.join("hello-1.0.0.prtwpkg");
    let created = package::create(&source, Some(&output)).unwrap();
    assert!(created.output.exists());
    assert_eq!(created.manifest.name, "hello");
    assert_eq!(created.manifest.version, "1.0.0");
    assert_eq!(created.manifest.files.len(), 2);

    let sidecar = root.join("hello-1.0.0.prtwpkg.sha256");
    assert!(sidecar.exists());
    let sidecar_text = fs::read_to_string(&sidecar).unwrap();
    assert!(sidecar_text.starts_with(&created.checksum));
    assert!(sidecar_text.contains("hello-1.0.0.prtwpkg"));

    // Default output name is name-version.prtwpkg in CWD-like location.
    let default_output = package::create(&source, None).unwrap();
    assert!(default_output
        .output
        .file_name()
        .unwrap()
        .to_string_lossy()
        .ends_with("hello-1.0.0.prtwpkg"));
}

#[test]
fn load_verifies_payload_checksums_and_rejects_tampering() {
    let root = temp_dir("load");
    let source = make_source(
        &root,
        "hello",
        "1.0.0",
        &[("bin/hello", 0o755, b"echo hello\n")],
    );
    let output = root.join("hello-1.0.0.prtwpkg");
    package::create(&source, Some(&output)).unwrap();

    // Good package loads fine.
    let package = package::load(&output).unwrap();
    assert_eq!(package.manifest.name, "hello");
    assert_eq!(package.files.len(), 1);

    // Tamper with payload: flip a byte in the archive.
    let mut data = fs::read(&output).unwrap();
    // Find the payload region by flipping a byte well into the file (after headers).
    let flip_at = data.len() / 2;
    data[flip_at] ^= 0x01;
    let tampered = root.join("tampered.prtwpkg");
    write(&tampered, &data);
    assert!(
        package::load(&tampered).is_err(),
        "tampered archive must fail verification"
    );
}

#[test]
fn install_list_files_remove_happy_path() {
    let root = temp_dir("install-root");
    let db = temp_dir("install-db");
    let source_root = temp_dir("install-source");
    let source = make_source(
        &source_root,
        "hello",
        "1.0.0",
        &[
            ("bin/hello", 0o755, b"echo hello\n"),
            ("share/doc/hello/README", 0o644, b"docs\n"),
        ],
    );
    let output = source_root.join("hello-1.0.0.prtwpkg");
    package::create(&source, Some(&output)).unwrap();

    // Install.
    let report = package::install(&output, &root, &db).unwrap();
    assert_eq!(report.name, "hello");
    assert_eq!(report.version, "1.0.0");
    assert_eq!(report.files, 2);
    assert!(root.join("bin/hello").exists());
    assert!(root.join("share/doc/hello/README").exists());

    // List shows the package.
    let list = package::list(&db).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "hello");
    assert_eq!(list[0].version, "1.0.0");
    assert_eq!(list[0].files, 2);

    // Files lists both paths.
    let files = package::installed_files("hello", &db).unwrap();
    let mut files: Vec<_> = files.into_iter().collect();
    files.sort();
    assert_eq!(files, vec!["bin/hello", "share/doc/hello/README"]);

    // Remove deletes both and cleans the database.
    let removed = package::remove("hello", &root, &db).unwrap();
    assert_eq!(removed.removed, 2);
    assert_eq!(removed.kept, 0);
    assert!(!root.join("bin/hello").exists());
    assert!(!root.join("share/doc/hello/README").exists());
    let after = package::list(&db).unwrap();
    assert!(after.is_empty());
}

#[test]
fn duplicate_install_is_refused() {
    let root = temp_dir("dup-root");
    let db = temp_dir("dup-db");
    let source_root = temp_dir("dup-source");
    let source = make_source(
        &source_root,
        "hello",
        "1.0.0",
        &[("bin/hello", 0o755, b"x\n")],
    );
    let output = source_root.join("hello-1.0.0.prtwpkg");
    package::create(&source, Some(&output)).unwrap();

    package::install(&output, &root, &db).unwrap();
    let result = package::install(&output, &root, &db);
    assert!(
        result.is_err(),
        "re-installing an existing package must fail"
    );
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("already installed"));
}

#[test]
fn modified_file_is_kept_on_remove() {
    let root = temp_dir("keep-root");
    let db = temp_dir("keep-db");
    let source_root = temp_dir("keep-source");
    let source = make_source(
        &source_root,
        "hello",
        "1.0.0",
        &[("bin/hello", 0o755, b"original\n")],
    );
    let output = source_root.join("hello-1.0.0.prtwpkg");
    package::create(&source, Some(&output)).unwrap();
    package::install(&output, &root, &db).unwrap();

    // Modify the installed file after installation.
    write(&root.join("bin/hello"), b"modified\n");

    let removed = package::remove("hello", &root, &db).unwrap();
    assert_eq!(removed.removed, 0);
    assert_eq!(removed.kept, 1);
    // File still exists because it was modified.
    assert_eq!(
        fs::read_to_string(root.join("bin/hello")).unwrap(),
        "modified\n"
    );
}

#[test]
fn remove_unknown_package_errors() {
    let root = temp_dir("unknown-root");
    let db = temp_dir("unknown-db");
    let result = package::remove("nope", &root, &db);
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("not installed"));
}

#[test]
fn install_records_manifest_for_listing() {
    let root = temp_dir("manifest-root");
    let db = temp_dir("manifest-db");
    let source_root = temp_dir("manifest-source");
    let source = make_source(&source_root, "zebra", "2.3.4", &[("bin/z", 0o755, b"z\n")]);
    let output = source_root.join("zebra-2.3.4.prtwpkg");
    package::create(&source, Some(&output)).unwrap();
    package::install(&output, &root, &db).unwrap();

    let list = package::list(&db).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "zebra");
    assert_eq!(list[0].version, "2.3.4");
}

#[test]
fn empty_database_lists_nothing() {
    let db = temp_dir("empty-db");
    let list = package::list(&db).unwrap();
    assert!(list.is_empty());
}

// A BTreeMap-based in-memory assertion that pack output is deterministic
// across two runs with identical source ordering.
#[test]
fn pack_output_is_deterministic() {
    let root = temp_dir("det");
    let source = make_source(
        &root,
        "hello",
        "1.0.0",
        &[("bin/b", 0o755, b"b\n"), ("bin/a", 0o644, b"a\n")],
    );
    let first = package::create(&source, Some(&root.join("a.prtwpkg"))).unwrap();
    let second = package::create(&source, Some(&root.join("b.prtwpkg"))).unwrap();
    assert_eq!(first.checksum, second.checksum);
    assert_eq!(first.manifest.files.len(), 2);
}

#[test]
fn repository_add_list_remove() {
    let db = temp_dir("repo-db");
    assert!(repository::list_repos(&db).unwrap().is_empty());

    repository::add_repo(&db, "example", "/packages/index").unwrap();
    let repos = repository::list_repos(&db).unwrap();
    assert_eq!(repos.len(), 1);
    assert_eq!(repos[0].name, "example");
    assert_eq!(repos[0].url, "/packages/index");

    // Replace an existing repo.
    repository::add_repo(&db, "example", "/other/index").unwrap();
    let repos = repository::list_repos(&db).unwrap();
    assert_eq!(repos.len(), 1);
    assert_eq!(repos[0].url, "/other/index");

    repository::remove_repo(&db, "example").unwrap();
    assert!(repository::list_repos(&db).unwrap().is_empty());

    // Removing a missing repo errors.
    assert!(repository::remove_repo(&db, "nope").is_err());
}

#[test]
fn repository_invalid_name_rejected() {
    let db = temp_dir("repo-invalid");
    assert!(repository::add_repo(&db, "../evil", "/x").is_err());
    assert!(repository::add_repo(&db, "a/b", "/x").is_err());
    assert!(repository::add_repo(&db, "", "/x").is_err());
}

#[test]
fn parse_index_handles_records_and_comments() {
    let text = "# a comment\n\nname=hello\nversion=1.0.0\ndescription=Hi\nurl=/pkg/hello.prtwpkg\nsha256=abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789\n\nname=other\nversion=2.0.0\ndescription=There\nurl=/pkg/other.prtwpkg\n";
    let entries = repository::parse_index(text).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "hello");
    assert_eq!(entries[0].version, "1.0.0");
    assert_eq!(entries[0].description, "Hi");
    assert_eq!(entries[0].url, "/pkg/hello.prtwpkg");
    assert_eq!(
        entries[0].sha256,
        Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789".to_string())
    );
    assert_eq!(entries[1].name, "other");
    assert_eq!(entries[1].sha256, None);
}

#[test]
fn parse_index_requires_name_and_version() {
    // A record without a name identifies nothing, so it is skipped.
    let entries = repository::parse_index("version=1.0.0\nurl=/x\n").unwrap();
    assert_eq!(entries.len(), 0);
    // A record without a version or url is malformed.
    assert!(repository::parse_index("name=hello\nurl=/x\n").is_err());
    assert!(repository::parse_index("name=hello\nversion=1.0.0\n").is_err());
}

#[test]
fn compare_versions_orders_correctly() {
    use std::cmp::Ordering;
    assert_eq!(
        repository::compare_versions("1.0.0", "1.0.0"),
        Ordering::Equal
    );
    assert_eq!(
        repository::compare_versions("1.0.0", "1.0.1"),
        Ordering::Less
    );
    assert_eq!(
        repository::compare_versions("1.0.1", "1.0.0"),
        Ordering::Greater
    );
    assert_eq!(
        repository::compare_versions("1.10.0", "1.2.0"),
        Ordering::Greater
    );
    assert_eq!(repository::compare_versions("1.2", "1.2.0"), Ordering::Less);
}

#[test]
fn search_and_find_package() {
    let db = temp_dir("search-db");
    repository::add_repo(&db, "example", "/packages/index").unwrap();

    // Write an index file for the repo.
    let index_path = db.join("repos").join("example");
    // repo url is /packages/index, but load_index reads that path. Point url at
    // a temp file instead for a self-contained test.
    repository::remove_repo(&db, "example").unwrap();
    let idx = temp_dir("index").join("index");
    write(
        &idx,
        "name=hello\nversion=1.0.0\ndescription=A\nurl=/pkg/hello.prtwpkg\n\nname=world\nversion=2.0.0\ndescription=B\nurl=/pkg/world.prtwpkg\n".as_bytes(),
    );
    repository::add_repo(&db, "example", idx.to_str().unwrap()).unwrap();

    let repo = repository::load_repository(&db).unwrap();
    assert_eq!(repo.entries.len(), 2);

    let found = repository::search(&repo.entries, "hello");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "hello");

    let found = repository::search(&repo.entries, "ZZZ");
    assert!(found.is_empty());

    let best = repository::find_package(&repo.entries, "hello").unwrap();
    assert_eq!(best.version, "1.0.0");
    assert!(repository::find_package(&repo.entries, "nope").is_none());
}

#[test]
fn repository_newest_version_first() {
    let idx = temp_dir("ver-index").join("index");
    write(
        &idx,
        "name=hello\nversion=1.0.0\ndescription=A\nurl=/pkg/hello-1.prtwpkg\n\nname=hello\nversion=2.3.4\ndescription=B\nurl=/pkg/hello-2.prtwpkg\n\nname=hello\nversion=1.5.0\ndescription=C\nurl=/pkg/hello-15.prtwpkg\n".as_bytes(),
    );
    let db = temp_dir("ver-db");
    repository::add_repo(&db, "example", idx.to_str().unwrap()).unwrap();
    let repo = repository::load_repository(&db).unwrap();
    let versions: Vec<_> = repo
        .entries
        .get("hello")
        .unwrap()
        .iter()
        .map(|e| e.version.as_str())
        .collect();
    assert_eq!(versions, vec!["2.3.4", "1.5.0", "1.0.0"]);
}

#[test]
fn manifest_depends_parse_and_render() {
    let text = "format=prtw-pkg-1\nname=hello\nversion=1.0.0\ndescription=Hi\ndepends=busybox\ndepends=libfoo\n\nfile 0755 0000000000000000000000000000000000000000000000000000000000000000 bin/hello\n";
    let m = Manifest::parse(text).unwrap();
    assert_eq!(m.depends, vec!["busybox", "libfoo"]);

    let rendered = m.render();
    let again = Manifest::parse(&rendered).unwrap();
    assert_eq!(again.depends, vec!["busybox", "libfoo"]);
    assert!(rendered.contains("depends=busybox"));
    assert!(rendered.contains("depends=libfoo"));

    // Empty depends is ignored.
    let text2 = "format=prtw-pkg-1\nname=hello\nversion=1.0.0\ndepends=\n";
    let m2 = Manifest::parse(text2).unwrap();
    assert!(m2.depends.is_empty());

    // Invalid depends name is ignored.
    let text3 = "format=prtw-pkg-1\nname=hello\nversion=1.0.0\ndepends=bad name!\n";
    let m3 = Manifest::parse(text3).unwrap();
    assert!(m3.depends.is_empty());
}

fn make_pkg_with_deps(
    root: &Path,
    name: &str,
    version: &str,
    depends: &[&str],
    files: &[(&str, u32, &[u8])],
) -> PathBuf {
    let dir = root.join(format!("pkg-{name}"));
    fs::create_dir_all(dir.join("files")).unwrap();
    let mut manifest =
        format!("format=prtw-pkg-1\nname={name}\nversion={version}\ndescription=test\n");
    for dep in depends {
        manifest.push_str(&format!("depends={dep}\n"));
    }
    if !files.is_empty() {
        manifest.push('\n');
    }
    for (path, mode, data) in files {
        write(&dir.join("files").join(path), data);
        manifest.push_str(&format!(
            "file {:04o} {} {}\n",
            mode,
            payload_hash(data),
            path
        ));
    }
    write(&dir.join("manifest"), manifest.as_bytes());
    dir
}

#[test]
fn resolve_dependencies_returns_dependencies_first() {
    let root = temp_dir("dep-resolve-root");
    let db = temp_dir("dep-resolve-db");
    let tmp = temp_dir("dep-resolve-tmp");

    // C has no dependencies.
    let src_c = make_pkg_with_deps(&root, "c", "1.0.0", &[], &[("bin/c", 0o755, b"c\n")]);
    let pkg_c = src_c.join("c-1.0.0.prtwpkg");
    package::create(&src_c, Some(&pkg_c)).unwrap();
    let hash_c = sha256sum(&pkg_c);

    // B depends on C.
    let src_b = make_pkg_with_deps(&root, "b", "1.0.0", &["c"], &[("bin/b", 0o755, b"b\n")]);
    let pkg_b = src_b.join("b-1.0.0.prtwpkg");
    package::create(&src_b, Some(&pkg_b)).unwrap();
    let hash_b = sha256sum(&pkg_b);

    // A depends on B.
    let src_a = make_pkg_with_deps(&root, "a", "1.0.0", &["b"], &[("bin/a", 0o755, b"a\n")]);
    let pkg_a = src_a.join("a-1.0.0.prtwpkg");
    package::create(&src_a, Some(&pkg_a)).unwrap();
    let hash_a = sha256sum(&pkg_a);

    // Write an index listing all three.
    let idx = temp_dir("index").join("index");
    write(
        &idx,
        format!(
            "name=a\nversion=1.0.0\ndescription=A\nurl={}\nsha256={}\n\n\
             name=b\nversion=1.0.0\ndescription=B\nurl={}\nsha256={}\n\n\
             name=c\nversion=1.0.0\ndescription=C\nurl={}\nsha256={}\n",
            pkg_a.display(),
            hash_a,
            pkg_b.display(),
            hash_b,
            pkg_c.display(),
            hash_c,
        )
        .as_bytes(),
    );
    repository::add_repo(&db, "example", idx.to_str().unwrap()).unwrap();

    let resolved = repository::resolve_dependencies(&db, "a", &tmp).unwrap();
    let names: Vec<_> = resolved.iter().map(|p| p.entry.name.as_str()).collect();
    assert_eq!(names, vec!["c", "b", "a"]);
}

#[test]
fn resolve_dependencies_detects_cycle() {
    let root = temp_dir("dep-cycle-root");
    let db = temp_dir("dep-cycle-db");
    let tmp = temp_dir("dep-cycle-tmp");

    // A depends on B, B depends on A.
    let src_a = make_pkg_with_deps(&root, "a", "1.0.0", &["b"], &[("bin/a", 0o755, b"a\n")]);
    let pkg_a = src_a.join("a-1.0.0.prtwpkg");
    package::create(&src_a, Some(&pkg_a)).unwrap();
    let hash_a = sha256sum(&pkg_a);

    let src_b = make_pkg_with_deps(&root, "b", "1.0.0", &["a"], &[("bin/b", 0o755, b"b\n")]);
    let pkg_b = src_b.join("b-1.0.0.prtwpkg");
    package::create(&src_b, Some(&pkg_b)).unwrap();
    let hash_b = sha256sum(&pkg_b);

    let idx = temp_dir("cycle-index").join("index");
    write(
        &idx,
        format!(
            "name=a\nversion=1.0.0\ndescription=A\nurl={}\nsha256={}\n\n\
             name=b\nversion=1.0.0\ndescription=B\nurl={}\nsha256={}\n",
            pkg_a.display(),
            hash_a,
            pkg_b.display(),
            hash_b,
        )
        .as_bytes(),
    );
    repository::add_repo(&db, "example", idx.to_str().unwrap()).unwrap();

    let result = repository::resolve_dependencies(&db, "a", &tmp);
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("dependency cycle"));
}

#[test]
fn install_and_upgrade_by_name() {
    let root = temp_dir("upgrade-root");
    let db = temp_dir("upgrade-db");
    let tmp = temp_dir("upgrade-tmp");

    // Create and index hello 1.0.0 (no dependencies).
    let src_v1 = make_pkg_with_deps(
        &tmp,
        "hello",
        "1.0.0",
        &[],
        &[("bin/hello", 0o755, b"v1\n")],
    );
    let pkg_v1 = src_v1.join("hello-1.0.0.prtwpkg");
    package::create(&src_v1, Some(&pkg_v1)).unwrap();
    let hash_v1 = sha256sum(&pkg_v1);

    let idx = temp_dir("upgrade-index").join("index");
    write(
        &idx,
        format!(
            "name=hello\nversion=1.0.0\ndescription=v1\nurl={}\nsha256={}\n",
            pkg_v1.display(),
            hash_v1,
        )
        .as_bytes(),
    );
    repository::add_repo(&db, "example", idx.to_str().unwrap()).unwrap();

    // Install 1.0.0.
    let report = package::install(&pkg_v1, &root, &db).unwrap();
    assert_eq!(report.version, "1.0.0");
    assert_eq!(fs::read_to_string(root.join("bin/hello")).unwrap(), "v1\n");

    // Create and index hello 2.0.0 (depends on nothing new).
    let src_v2 = make_pkg_with_deps(
        &tmp,
        "hello",
        "2.0.0",
        &[],
        &[("bin/hello", 0o755, b"v2\n")],
    );
    let pkg_v2 = src_v2.join("hello-2.0.0.prtwpkg");
    package::create(&src_v2, Some(&pkg_v2)).unwrap();
    let hash_v2 = sha256sum(&pkg_v2);

    // Update index to 2.0.0.
    write(
        &idx,
        format!(
            "name=hello\nversion=2.0.0\ndescription=v2\nurl={}\nsha256={}\n",
            pkg_v2.display(),
            hash_v2,
        )
        .as_bytes(),
    );

    // Upgrade.
    let report = package::upgrade("hello", &root, &db).unwrap();
    assert_eq!(report.version, "2.0.0");
    assert_eq!(fs::read_to_string(root.join("bin/hello")).unwrap(), "v2\n");

    // Upgrading again to same version should error.
    let result = package::upgrade("hello", &root, &db);
    assert!(result.is_err());
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("already at version"));

    // Installing unknown package errors.
    let result = package::upgrade("nope", &root, &db);
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("not installed"));
}

/// Compute the SHA-256 hex digest of a file.
fn sha256sum(path: &Path) -> String {
    let data = fs::read(path).unwrap();
    crate::pkg::sha256::hex(&crate::pkg::sha256::digest(&data))
}

#[test]
fn trusted_keys_add_list_remove() {
    let db = temp_dir("keystore-db");
    assert!(keystore::list_trusted_keys(&db).unwrap().is_empty());

    keystore::add_trusted_key(&db, "my-key", &"a".repeat(64)).unwrap();
    let keys = keystore::list_trusted_keys(&db).unwrap();
    assert_eq!(keys, vec!["my-key"]);

    // Replace an existing key.
    keystore::add_trusted_key(&db, "my-key", &"b".repeat(64)).unwrap();
    let keys = keystore::list_trusted_keys(&db).unwrap();
    assert_eq!(keys, vec!["my-key"]);
    assert_eq!(
        keystore::read_trusted_key(&db, "my-key").unwrap(),
        "b".repeat(64)
    );

    keystore::remove_trusted_key(&db, "my-key").unwrap();
    assert!(keystore::list_trusted_keys(&db).unwrap().is_empty());

    // Removing a missing key errors.
    assert!(keystore::remove_trusted_key(&db, "nope").is_err());
}

#[test]
fn trusted_key_invalid_name_or_hex_rejected() {
    let db = temp_dir("keystore-invalid");
    assert!(keystore::add_trusted_key(&db, "../evil", &"a".repeat(64)).is_err());
    assert!(keystore::add_trusted_key(&db, "a/b", &"a".repeat(64)).is_err());
    assert!(keystore::add_trusted_key(&db, "", &"a".repeat(64)).is_err());
    assert!(keystore::add_trusted_key(&db, "key", "not-hex").is_err());
    assert!(keystore::add_trusted_key(&db, "key", &"a".repeat(63)).is_err());
    assert!(keystore::add_trusted_key(&db, "key", &"a".repeat(65)).is_err());
}

#[test]
fn parse_signature_accepts_valid_and_rejects_invalid() {
    let (name, sig) = keystore::parse_signature(
        "my-key\n0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n",
    )
    .unwrap();
    assert_eq!(name, "my-key");
    assert_eq!(
        sig,
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
    );

    // Too few lines.
    assert!(keystore::parse_signature("my-key\n").is_err());
    // Too many lines.
    assert!(keystore::parse_signature("my-key\nabcd1234\nextra\n").is_err());
    // Invalid hex length.
    assert!(keystore::parse_signature("my-key\nshort\n").is_err());
}

#[test]
fn verify_signature_matches_archive() {
    let db = temp_dir("verify-db");
    let tmp = temp_dir("verify-tmp");

    // Create a dummy archive and record its hash.
    let archive = tmp.join("test.prtwpkg");
    fs::write(&archive, b"fake archive data").unwrap();
    let hash = sha256sum(&archive);

    // Add a trusted key whose pubkey matches nothing (only key name matters).
    keystore::add_trusted_key(&db, "my-key", &"a".repeat(64)).unwrap();

    // Write a signature file with the correct hash.
    let sig = tmp.join("test.prtwpkg.sig");
    fs::write(&sig, format!("my-key\n{hash}\n")).unwrap();
    keystore::verify_signature(&db, &archive, &sig).unwrap();

    // Wrong hash fails.
    let sig_bad = tmp.join("test-bad.prtwpkg.sig");
    fs::write(
        &sig_bad,
        "my-key\n0000000000000000000000000000000000000000000000000000000000000000\n",
    )
    .unwrap();
    let result = keystore::verify_signature(&db, &archive, &sig_bad);
    assert!(result.is_err());

    // Unknown key fails.
    let sig_unknown = tmp.join("test-unknown.prtwpkg.sig");
    fs::write(&sig_unknown, format!("unknown-key\n{hash}\n")).unwrap();
    let result = keystore::verify_signature(&db, &archive, &sig_unknown);
    assert!(result.is_err());

    // Missing signature file fails.
    let sig_missing = tmp.join("nonexistent.sig");
    let result = keystore::verify_signature(&db, &archive, &sig_missing);
    assert!(result.is_err());
}
