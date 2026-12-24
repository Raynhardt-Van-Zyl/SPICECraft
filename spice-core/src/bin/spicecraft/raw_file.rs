//! A result file that is either complete or not there.
use std::{
    ffi::OsStr,
    fmt::Display,
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    process,
};

/// Collects the output in a file beside the target and takes the target's
/// place at the end. Until then an earlier file keeps its contents.
pub struct RawFile<'a> {
    target: &'a OsStr,
    /// The target behind any symbolic links.
    destination: PathBuf,
    partial: PathBuf,
    writer: Option<BufWriter<File>>,
    error: bool,
}

impl<'a> RawFile<'a> {
    /// Fail before the simulation if the file cannot be written. The command
    /// must not replace one of its `inputs`.
    pub fn create(target: &'a OsStr, inputs: &[&OsStr]) -> io::Result<Self> {
        let refuse = |reason: &dyn Display| Err(describe(target, reason));
        let destination = match fs::metadata(target) {
            Ok(present) => {
                if !present.is_file() {
                    return refuse(&"the RAW output must be a regular file");
                }
                let path = fs::canonicalize(target).map_err(|error| describe(target, error))?;
                let is_input = |input: &&OsStr| fs::canonicalize(input).is_ok_and(|p| p == path);
                if inputs.iter().any(is_input) {
                    return refuse(&"the RAW file cannot replace an input");
                }
                if present.permissions().readonly() {
                    return refuse(&"the file is read-only");
                }
                path
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                follow_links(target).map_err(|error| describe(target, error))?
            }
            Err(error) => return refuse(&error),
        };
        // `file_name` takes `sub/` and `sub/.` for a file with the name `sub`.
        let spelling = destination.as_os_str().as_encoded_bytes();
        let name = destination.file_name();
        if !name.is_some_and(|name| spelling.ends_with(name.as_encoded_bytes())) {
            return refuse(&"the RAW output must be a regular file");
        }
        // An interrupted run leaves its partial file. Never reuse that name.
        for number in 0..100 {
            // Without the name of the target, which can have the full length
            // that the file system allows.
            let partial = format!("spicecraft-{}-{number}.partial", process::id());
            let partial = destination.with_file_name(partial);
            match File::options().write(true).create_new(true).open(&partial) {
                Ok(file) => {
                    return Ok(Self {
                        target,
                        destination,
                        partial,
                        writer: Some(BufWriter::new(file)),
                        error: false,
                    })
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return refuse(&error),
            }
        }
        refuse(&"too many partial files beside it")
    }

    /// Whether a write failed, as opposed to an analysis.
    pub fn is_broken(&self) -> bool {
        self.error
    }

    /// Put the complete file in its place.
    pub fn finish(mut self) -> io::Result<()> {
        let writer = self.writer.take().expect("a file is finished once");
        let written = writer
            .into_inner()
            .map_err(io::IntoInnerError::into_error)
            .and_then(|file| {
                if let Ok(present) = fs::metadata(&self.destination) {
                    file.set_permissions(present.permissions())?;
                }
                // A full disk can show up here at the latest.
                file.sync_all()
            });
        if let Err(error) = written {
            let _ = fs::remove_file(&self.partial);
            return Err(describe(self.target, error));
        }
        // A viewer may hold the old file open on Windows. The results are
        // complete, so do not throw them away.
        fs::rename(&self.partial, &self.destination).map_err(|error| {
            let partial = self.partial.display();
            describe(
                self.target,
                format!("{error}. The complete results are in {partial}"),
            )
        })
    }
}

impl Drop for RawFile<'_> {
    fn drop(&mut self) {
        // Windows removes a file only after it is closed.
        if self.writer.take().is_some() {
            let _ = fs::remove_file(&self.partial);
        }
    }
}

impl Write for RawFile<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let writer = self.writer.as_mut().expect("the file is open");
        writer.write(bytes).map_err(|error| {
            self.error = true;
            describe(self.target, error)
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        let writer = self.writer.as_mut().expect("the file is open");
        writer.flush().map_err(|error| {
            self.error = true;
            describe(self.target, error)
        })
    }
}

/// The missing file that a chain of symbolic links leads to.
fn follow_links(target: &OsStr) -> io::Result<PathBuf> {
    let mut path = PathBuf::from(target);
    // More links than any system follows, in case they change meanwhile.
    for _ in 0..64 {
        if !fs::symlink_metadata(&path).is_ok_and(|entry| entry.is_symlink()) {
            return Ok(path);
        }
        let next = fs::read_link(&path)?;
        path.pop();
        path.push(next);
    }
    Err(io::Error::other("too many symbolic links"))
}

fn describe(target: &OsStr, reason: impl Display) -> io::Error {
    io::Error::other(format!("{}: {reason}", Path::new(target).display()))
}
