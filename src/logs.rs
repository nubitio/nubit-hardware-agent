//! Reading the agent's own log file for the panel.

use std::{
    io::{Read, Seek, SeekFrom},
    path::Path,
};

/// The first read returns at most this much of the end of the file.
const TAIL_BYTES: u64 = 256 * 1024;
/// A follow-up read never returns more than this at once.
const CHUNK_BYTES: u64 = 1024 * 1024;

pub struct LogChunk {
    /// Pass this to the next read to get only what was written since.
    pub offset: u64,
    /// The caller must drop the lines it has: this is the first read, or the file was
    /// truncated or replaced.
    pub reset: bool,
    pub lines: Vec<String>,
}

/// Returns the complete lines after `offset` (`None` for the tail of the file).
pub fn read_log(path: &Path, offset: Option<u64>) -> std::io::Result<LogChunk> {
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LogChunk {
                offset: 0,
                reset: true,
                lines: Vec::new(),
            });
        }
        Err(err) => return Err(err),
    };
    let len = file.metadata()?.len();

    let (start, reset) = match offset {
        Some(offset) if offset <= len => (offset, false),
        _ => (len.saturating_sub(TAIL_BYTES), true),
    };

    file.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::new();
    file.take(CHUNK_BYTES).read_to_end(&mut buf)?;

    // Skip the partial line a tail read lands in, and hold back an unfinished last line.
    let head = if reset && start > 0 {
        buf.iter()
            .position(|b| *b == b'\n')
            .map_or(buf.len(), |i| i + 1)
    } else {
        0
    };
    let tail = buf
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or(head, |i| i + 1)
        .max(head);

    let lines = String::from_utf8_lossy(&buf[head..tail])
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_owned)
        .collect();

    Ok(LogChunk {
        offset: start + tail as u64,
        reset,
        lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_whole_lines_and_resumes_from_offset() {
        let dir = std::env::temp_dir().join(format!("nha-log-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent.log");

        std::fs::write(&path, "one\ntwo\npart").unwrap();
        let first = read_log(&path, None).unwrap();
        assert_eq!(first.lines, ["one", "two"]);
        assert!(first.reset);
        assert_eq!(first.offset, 8);

        std::fs::write(&path, "one\ntwo\npartial done\nthree\n").unwrap();
        let next = read_log(&path, Some(8)).unwrap();
        assert_eq!(next.lines, ["partial done", "three"]);
        assert!(!next.reset);

        // Truncated file: the old offset is past the end, so the caller starts over.
        std::fs::write(&path, "new\n").unwrap();
        let after = read_log(&path, Some(999)).unwrap();
        assert!(after.reset);
        assert_eq!(after.lines, ["new"]);

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
