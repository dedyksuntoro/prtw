//! Minimal USTAR archive reader and writer.
//!
//! A PRTW package is a plain tar archive with two kinds of entries:
//!
//! ```text
//! manifest
//! files/<path>
//! ```
//!
//! Keeping the container to standard tar means a package can be inspected with
//! ordinary tools. Only regular files are supported in v0; symlinks, device
//! nodes, and ownership metadata are rejected or ignored.

use std::io;

const BLOCK: usize = 512;
const NAME_LEN: usize = 100;
const PREFIX_LEN: usize = 155;

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: String,
    pub mode: u32,
    pub data: Vec<u8>,
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Split a long path into the USTAR name/prefix fields.
fn split_name(path: &str) -> io::Result<(&str, &str)> {
    if path.is_empty() {
        return Err(invalid("empty path in tar archive".to_string()));
    }
    if path.len() <= NAME_LEN {
        return Ok((path, ""));
    }

    for (index, _) in path.match_indices('/').rev() {
        let prefix = &path[..index];
        let name = &path[index + 1..];
        if prefix.len() <= PREFIX_LEN && !name.is_empty() && name.len() <= NAME_LEN {
            return Ok((name, prefix));
        }
    }

    Err(invalid(format!(
        "path is too long for a USTAR archive: {path}"
    )))
}

fn put_octal(field: &mut [u8], value: u64, what: &str) -> io::Result<()> {
    let width = field.len() - 1;
    let text = format!("{value:0width$o}");
    if text.len() > width {
        return Err(invalid(format!("{what} does not fit in a tar header")));
    }
    field[..width].fill(b'0');
    field[width - text.len()..width].copy_from_slice(text.as_bytes());
    field[width] = 0;
    Ok(())
}

fn header(path: &str, mode: u32, size: u64, typeflag: u8) -> io::Result<[u8; BLOCK]> {
    let (name, prefix) = split_name(path)?;
    let mut block = [0u8; BLOCK];

    block[..name.len()].copy_from_slice(name.as_bytes());
    block[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());

    put_octal(&mut block[100..108], u64::from(mode), "mode")?;
    put_octal(&mut block[108..116], 0, "uid")?;
    put_octal(&mut block[116..124], 0, "gid")?;
    put_octal(&mut block[124..136], size, "size")?;
    // A fixed mtime keeps package archives reproducible.
    put_octal(&mut block[136..148], 0, "mtime")?;

    block[156] = typeflag;
    block[257..263].copy_from_slice(b"ustar\0");
    block[263..265].copy_from_slice(b"00");
    block[265..269].copy_from_slice(b"root");
    block[297..301].copy_from_slice(b"root");

    // The checksum is computed with the checksum field itself filled by spaces.
    block[148..156].fill(b' ');
    let sum: u64 = block.iter().map(|&byte| u64::from(byte)).sum();
    let text = format!("{sum:06o}");
    if text.len() != 6 {
        return Err(invalid(
            "tar checksum does not fit in the header".to_string(),
        ));
    }
    block[148..154].copy_from_slice(text.as_bytes());
    block[154] = 0;
    block[155] = b' ';

    Ok(block)
}

/// Write entries as a USTAR archive. The result is deterministic when the input
/// order is deterministic.
pub fn write(entries: &[Entry]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();

    for entry in entries {
        validate_write_path(&entry.path)?;
        let block = header(&entry.path, entry.mode, entry.data.len() as u64, b'0')?;
        out.extend_from_slice(&block);
        out.extend_from_slice(&entry.data);
        let padding = (BLOCK - entry.data.len() % BLOCK) % BLOCK;
        out.resize(out.len() + padding, 0);
    }

    out.resize(out.len() + BLOCK * 2, 0);
    Ok(out)
}

fn parse_octal(field: &[u8], what: &str) -> io::Result<u64> {
    let end = field
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(field.len());
    let mut text = &field[..end];
    while text.first() == Some(&b' ') {
        text = &text[1..];
    }
    while text.last() == Some(&b' ') {
        text = &text[..text.len() - 1];
    }
    if text.is_empty() {
        return Ok(0);
    }
    let text = std::str::from_utf8(text)
        .map_err(|_| invalid(format!("invalid {what} field in tar header")))?;
    u64::from_str_radix(text, 8).map_err(|_| invalid(format!("invalid {what} field in tar header")))
}

fn field_string(field: &[u8]) -> String {
    let end = field
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end])
        .trim_end_matches(' ')
        .to_string()
}

fn checksum(block: &[u8]) -> u64 {
    block.iter().map(|&byte| u64::from(byte)).sum()
}

fn is_zero(block: &[u8]) -> bool {
    block.iter().all(|&byte| byte == 0)
}

fn normalize_path(path: &str) -> io::Result<String> {
    let mut path = path;
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    while path.ends_with('/') {
        path = &path[..path.len() - 1];
    }

    if path.is_empty()
        || path.starts_with('/')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(invalid(format!("unsafe path in tar archive: {path}")));
    }

    Ok(path.to_string())
}

fn verify_checksum(block: &[u8]) -> io::Result<()> {
    let stored = parse_octal(&block[148..156], "checksum")?;
    let mut copy = [0u8; BLOCK];
    copy.copy_from_slice(block);
    copy[148..156].fill(b' ');
    if stored != checksum(&copy) {
        return Err(invalid("tar header checksum mismatch".to_string()));
    }
    Ok(())
}

/// Validate a path before it is written into an archive. Paths must be relative,
/// non-empty, and free of `..` or `.` components so an archive can never escape
/// its extraction root.
fn validate_write_path(path: &str) -> io::Result<()> {
    if path.is_empty() || path.starts_with('/') {
        return Err(invalid(format!("unsafe path in tar archive: {path}")));
    }
    if path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(invalid(format!("unsafe path in tar archive: {path}")));
    }
    Ok(())
}

/// Read a USTAR archive. GNU long-name entries are supported; other metadata
/// entries (pax, global headers) are skipped.
pub fn read(data: &[u8]) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    let mut pending_name: Option<String> = None;
    let mut offset = 0usize;

    while offset + BLOCK <= data.len() {
        let block = &data[offset..offset + BLOCK];
        if is_zero(block) {
            break;
        }
        verify_checksum(block)?;

        let raw_name = field_string(&block[..NAME_LEN]);
        let prefix = field_string(&block[345..345 + PREFIX_LEN]);
        let name = if prefix.is_empty() {
            raw_name
        } else {
            format!("{prefix}/{raw_name}")
        };
        let mode = parse_octal(&block[100..108], "mode")? as u32;
        let size = parse_octal(&block[124..136], "size")? as usize;
        let typeflag = block[156];

        offset += BLOCK;
        if offset + size > data.len() {
            return Err(invalid(format!(
                "truncated tar entry: {name} needs {size} bytes"
            )));
        }
        let payload = &data[offset..offset + size];
        offset += size;
        let padding = (BLOCK - size % BLOCK) % BLOCK;
        if offset + padding > data.len() {
            return Err(invalid(format!("truncated tar padding after {name}")));
        }
        offset += padding;

        match typeflag {
            b'L' => {
                let end = payload
                    .iter()
                    .position(|&byte| byte == 0)
                    .unwrap_or(payload.len());
                pending_name = Some(String::from_utf8_lossy(&payload[..end]).to_string());
            }
            b'K' => {}
            b'x' | b'g' => {}
            b'5' => {
                pending_name = None;
            }
            b'0' | 0 => {
                let path = pending_name.take().unwrap_or(name);
                entries.push(Entry {
                    path: normalize_path(&path)?,
                    mode: mode & 0o7777,
                    data: payload.to_vec(),
                });
            }
            other => {
                return Err(invalid(format!(
                    "unsupported tar entry type {:?} for {name}",
                    other as char
                )));
            }
        }
    }

    Ok(entries)
}
