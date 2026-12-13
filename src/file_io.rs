use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

/// Reject oversized inputs before allocating or parsing them. Keep the read bounded
/// even if the file grows between the metadata check and the read.
pub fn read_limited(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "expected a regular file"));
    }
    let too_large = || io::Error::new(io::ErrorKind::InvalidData, format!("file exceeds {limit} bytes"));
    if metadata.len() > limit {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(too_large());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_file_reads_accept_the_limit_and_reject_more() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data");
        fs::write(&path, b"12345").unwrap();
        assert_eq!(read_limited(&path, 5).unwrap(), b"12345");
        assert_eq!(read_limited(&path, 4).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(
            read_limited(dir.path(), 5).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }
}
