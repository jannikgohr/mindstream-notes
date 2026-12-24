//! Reading a source's notes in groups, through [`ImportFiles::read_ahead`].

use std::collections::VecDeque;
use std::io;

use super::files::ImportFiles;

/// How many notes one group may hold, and how many bytes of bodies may wait
/// before phase 2 reaches them.
pub const READ_AHEAD_FILES: usize = 64;
pub const READ_AHEAD_BYTES: usize = 4 * 1024 * 1024;

fn read_group(
    files: &dyn ImportFiles,
    paths: &[String],
    limit: Option<usize>,
    budget: usize,
) -> Vec<io::Result<Vec<u8>>> {
    let group: Vec<&str> = paths
        .iter()
        .take(READ_AHEAD_FILES)
        .map(String::as_str)
        .collect();
    files.read_ahead(&group, limit, budget)
}

/// Read every path in order, whole or its first `limit` bytes.
pub fn read_each(
    files: &dyn ImportFiles,
    paths: &[String],
    limit: Option<usize>,
    mut each: impl FnMut(&str, io::Result<Vec<u8>>),
) {
    let mut rest = paths;
    while !rest.is_empty() {
        let read = read_group(files, rest, limit, READ_AHEAD_BYTES);
        // Reading nothing would never end.
        let count = read.len().max(1);
        for (path, bytes) in rest.iter().zip(read) {
            each(path, bytes);
        }
        rest = &rest[count..];
    }
}

/// The notes phase 2 loads one at a time, in the order it loads them.
#[derive(Default)]
pub struct ReadAhead {
    paths: Vec<String>,
    /// Bodies read before phase 2 asked for them, and where in `paths` the
    /// next read starts.
    waiting: VecDeque<(String, io::Result<Vec<u8>>)>,
    next: usize,
}

impl ReadAhead {
    pub fn new(paths: Vec<String>) -> Self {
        Self {
            paths,
            ..Self::default()
        }
    }

    /// One note's bytes, from what was read ahead or with the notes after it.
    pub fn read(&mut self, files: &dyn ImportFiles, path: &str) -> io::Result<Vec<u8>> {
        while let Some((ahead, bytes)) = self.waiting.pop_front() {
            if ahead == path {
                return bytes;
            }
        }
        let Some(start) = self.paths[self.next..]
            .iter()
            .position(|note| note == path)
            .map(|offset| self.next + offset)
        else {
            return files.read(path);
        };
        let rest = &self.paths[start..];
        let read = read_group(files, rest, None, READ_AHEAD_BYTES);
        self.next = start + read.len();
        self.waiting.extend(rest.iter().cloned().zip(read));
        match self.waiting.pop_front() {
            Some((_, bytes)) => bytes,
            None => files.read(path),
        }
    }
}
