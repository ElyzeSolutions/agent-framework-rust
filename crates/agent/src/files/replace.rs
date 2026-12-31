//! Writes a file in one step.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

/// Moves a complete file to its place. A program can bring its own, for example for a network drive with short locks.
pub trait MoveFile: Send + Sync {
    /// Moves a file. The new place can have a file already: it is replaced in one step.
    ///
    /// # Errors
    ///
    /// The file system refuses it. Then the old file stays.
    fn move_file(&self, from: &Path, to: &Path) -> io::Result<()>;

    /// The waits before another try, when the file system says "permission denied". Without one there is one try.
    fn waits(&self) -> &[Duration] {
        &[]
    }
}

/// The file system of the machine.
///
/// Windows says "permission denied" for a moment when another program reads the file, so it gets three tries there. On other systems
/// the same answer is final.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemMove;

impl MoveFile for SystemMove {
    fn move_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn waits(&self) -> &[Duration] {
        const WAITS: [Duration; 2] = [Duration::from_millis(10), Duration::from_millis(20)];
        if cfg!(windows) { &WAITS } else { &[] }
    }
}

/// Writes a file. A reader sees the old file or the new one, and never a part. It blocks the thread.
///
/// # Errors
///
/// The file system refuses it. Then the old file stays, and no other file is left.
pub fn replace_file(path: &Path, bytes: &[u8], mover: &dyn MoveFile) -> io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let part = path.with_file_name(format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple()));
    // `create_new` never follows a link that somebody put there.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&part)?;
    let written = file.write_all(bytes);
    drop(file);
    let moved = written.and_then(|()| move_with_waits(&part, path, mover));
    if moved.is_err() {
        // The first error says more than a second one.
        let _ = fs::remove_file(&part);
    }
    moved
}

fn move_with_waits(from: &Path, to: &Path, mover: &dyn MoveFile) -> io::Result<()> {
    let mut waits = mover.waits().iter();
    loop {
        match mover.move_file(from, to) {
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => match waits.next() {
                Some(wait) => std::thread::sleep(*wait),
                None => return Err(error),
            },
            done => return done,
        }
    }
}
