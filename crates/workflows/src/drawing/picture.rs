//! Files, and the program of Graphviz.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::ErrorKind as IoErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::str::FromStr;

use agent_framework_core::types::{Error, ErrorKind, Result};
use uuid::Uuid;

/// The kind of a file with a drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DrawingFormat {
    /// A picture for the web.
    Svg,
    /// A picture of pixels.
    Png,
    /// A page.
    Pdf,
    /// The text for Graphviz. It needs no other program.
    Dot,
}

impl DrawingFormat {
    /// The name, which is also the extension of a file.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Png => "png",
            Self::Pdf => "pdf",
            Self::Dot => "dot",
        }
    }
}

impl FromStr for DrawingFormat {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self> {
        let all = [Self::Svg, Self::Png, Self::Pdf, Self::Dot];
        let found = all.into_iter().find(|one| one.as_str() == name);
        found.ok_or_else(|| {
            invalid(format!(
                "Unsupported format: {name}. Supported formats: svg, png, pdf, dot"
            ))
        })
    }
}

/// The path of the file, with the extension of the format.
pub(super) fn path(format: DrawingFormat, path: &Path) -> Result<PathBuf> {
    match path.extension() {
        None => Ok(path.with_extension(format.as_str())),
        Some(found) if found.eq_ignore_ascii_case(format.as_str()) => Ok(path.to_owned()),
        Some(found) => Err(invalid(format!(
            "File extension .{} doesn't match format {}",
            found.to_string_lossy(),
            format.as_str()
        ))),
    }
}

pub(super) fn save(format: DrawingFormat, path: &Path, text: &str, program: &OsStr) -> Result<()> {
    if format == DrawingFormat::Dot {
        return fs::write(path, text).map_err(|error| failed(path, error));
    }
    // The program reads a file: with a pipe, both sides could wait for each other.
    let input = Input(path.with_extension(format!("{}.dot", Uuid::new_v4().simple())));
    fs::write(&input.0, text).map_err(|error| failed(&input.0, error))?;
    let file = fs::File::open(&input.0).map_err(|error| failed(&input.0, error))?;
    let mut output = OsString::from("-o");
    output.push(path);
    let done = Command::new(program)
        .arg(format!("-T{}", format.as_str()))
        .arg(output)
        .stdin(Stdio::from(file))
        .output()
        .map_err(|error| {
            if error.kind() == IoErrorKind::NotFound {
                let text = "The graphviz executables are not found. Install Graphviz (https://graphviz.org/download/), or tell where \
                            the program `dot` is.";
                return Error::new(ErrorKind::Workflow, text).with_source(error);
            }
            Error::new(ErrorKind::Workflow, format!("Graphviz did not start: {error}"))
                .with_source(error)
        })?;
    if done.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&done.stderr);
    let text = format!("Graphviz failed ({}): {}", done.status, text.trim());
    Err(Error::new(ErrorKind::Workflow, text))
}

/// The file for the program. It goes away at the end.
struct Input(PathBuf);

impl Drop for Input {
    fn drop(&mut self) {
        // It can be missing when it could not be written.
        let _ = fs::remove_file(&self.0);
    }
}

fn failed(path: &Path, error: std::io::Error) -> Error {
    let text = format!("Cannot write the drawing to {}: {error}", path.display());
    Error::new(ErrorKind::Workflow, text).with_source(error)
}

fn invalid(text: String) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
