//! Unpacks a ZIP file in memory. The file comes from a stranger, so each limit counts what really comes out.

use std::collections::BTreeMap;
use std::io::Read;

use flate2::bufread::DeflateDecoder;
use rawzip::{CompressionMethod, ZipArchive};

use super::reason::Reason;

/// The files by their path, with `/` between the names.
pub(super) type Files = BTreeMap<String, Vec<u8>>;

/// True for a ZIP file: by its first bytes, or else by what the server says about it.
pub(super) fn is_zip(data: &[u8], media_type: Option<&str>, url: &str) -> bool {
    // The first bytes of gzip win over a wrong media type.
    if data.starts_with(&[0x1F, 0x8B]) {
        return false;
    }
    if matches!(data, [b'P', b'K', 3 | 5 | 7, _, ..]) {
        return true;
    }
    let media_type = media_type.unwrap_or_default().trim().to_lowercase();
    matches!(
        media_type.as_str(),
        "application/zip" | "application/x-zip-compressed"
    ) || url.to_lowercase().ends_with(".zip")
}

/// The files of a ZIP file.
///
/// Two files with the same path, a path that leads out, and a file that breaks a limit refuse the whole archive: nobody could say which
/// part of it is honest.
pub(super) fn unpack(data: &[u8], max_files: usize, max_bytes: usize) -> Result<Files, Reason> {
    let failed = |error: rawzip::Error| Reason::new("the ZIP file is broken").with(error);
    let archive = ZipArchive::from_slice(data).map_err(failed)?;
    let mut entries = archive.entries();
    let mut files = Files::new();
    let mut count = 0;
    let mut bytes_left = max_bytes;
    while let Some(entry) = entries.next_entry().map_err(failed)? {
        if entry.is_dir() {
            continue;
        }
        count += 1;
        if count > max_files {
            return Err(Reason::new(format!(
                "Skill archive exceeds the maximum allowed file count ({max_files})."
            )));
        }
        let path = entry.file_path();
        let path = String::from_utf8_lossy(path.as_bytes());
        let Some(name) = usual_path(&path)? else {
            continue;
        };
        if files.contains_key(&name) {
            let names = format!("'{path}', normalized path '{name}'");
            return Err(Reason::new("Duplicate archive member").with(names));
        }
        let method = entry.compression_method();
        let entry = archive.get_entry(entry.wayfinder()).map_err(failed)?;
        let content = if method == CompressionMethod::STORE {
            read(entry.verifying_reader(entry.data()), bytes_left)?
        } else if method == CompressionMethod::DEFLATE {
            let reader = DeflateDecoder::new(entry.data());
            read(entry.verifying_reader(reader), bytes_left)?
        } else {
            let text = format!("Skill archive uses the compression {method}.");
            return Err(Reason::new(text));
        };
        bytes_left -= content.len();
        files.insert(name, content);
    }
    Ok(files)
}

/// Reads one file, and stops one byte after the limit.
fn read(reader: impl Read, limit: usize) -> Result<Vec<u8>, Reason> {
    let mut content = Vec::new();
    let limit_and_one = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    let mut reader = reader.take(limit_and_one);
    let result = reader.read_to_end(&mut content);
    result.map_err(|error| Reason::new("a file of the archive is broken").with(error))?;
    if content.len() > limit {
        return Err("Skill archive exceeds the maximum allowed uncompressed size.".into());
    }
    Ok(content)
}

/// The path without empty parts, `.` and a `/` at its start. `None`: no name is left. A path with `..` is an attack.
fn usual_path(path: &str) -> Result<Option<String>, Reason> {
    if path.trim().is_empty() {
        return Ok(None);
    }
    let slashes = path.replace('\\', "/");
    if slashes.split('/').any(|part| part == "..") {
        let text = "Skill archive member attempts to escape the skill namespace";
        return Err(Reason::new(text).with(path));
    }
    let parts = slashes.split('/').filter(|part| !matches!(*part, "" | "."));
    let path = parts.collect::<Vec<_>>().join("/");
    Ok((!path.is_empty()).then_some(path))
}
