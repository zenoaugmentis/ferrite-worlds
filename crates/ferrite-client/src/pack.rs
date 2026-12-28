use std::fs::File;
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha1::{Digest, Sha1};
use zip::{ZipArchive, result::ZipError};

// Limits apply to the uncompressed entry, including directory packs.
const MAX_METADATA: u64 = 1024 * 1024;
const MAX_PNG: u64 = 32 * 1024 * 1024;
// S05 client SHA-1: e80d9b3bf5085002218d4be59e668bac718abbc6
const CLIENT_SHA1: [u8; 20] = [
    0xe8, 0x0d, 0x9b, 0x3b, 0xf5, 0x08, 0x50, 0x02, 0x21, 0x8d, 0x4b, 0xe5, 0x9e, 0x66, 0x8b, 0xac,
    0x71, 0x8a, 0xbb, 0xc6,
];

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub struct Pack {
    pub label: String,
    source: Source,
}

enum Source {
    Archive(Box<ZipArchive<File>>),
    Directory(PathBuf),
}

impl Pack {
    pub fn open(path: &Path, base: bool, layer: usize) -> Result<Self> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let label = format!("layer {layer} ({name})");
        let source = Source::open(path, base).map_err(|error| format!("{label}: {error}"))?;
        Ok(Self { label, source })
    }

    pub fn validate_metadata(&mut self) -> Result<()> {
        let bytes = self.read("pack.mcmeta")?.ok_or("missing pack.mcmeta")?;
        let metadata: Value = serde_json::from_slice(&bytes)?;
        match metadata
            .pointer("/pack/pack_format")
            .and_then(Value::as_u64)
        {
            Some(1 | 2) => Ok(()),
            Some(format) => Err(format!("unsupported pack_format {format}").into()),
            None => Err("missing or invalid pack_format".into()),
        }
    }

    pub fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        validate_name(name)?;
        let limit = if name.ends_with(".mcmeta") {
            MAX_METADATA
        } else {
            MAX_PNG
        };
        match &mut self.source {
            Source::Archive(archive) => match archive.by_name(name) {
                Ok(entry) if entry.is_file() => read_limited(entry, limit).map(Some),
                Ok(_) | Err(ZipError::FileNotFound) => Ok(None),
                Err(error) => Err(error.into()),
            },
            Source::Directory(root) => {
                let path = match root.join(name).canonicalize() {
                    Ok(path) => path,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                    Err(error) => return Err(error.into()),
                };
                if !path.starts_with(&*root) {
                    return Err("asset path escapes pack root".into());
                }
                if !path.metadata()?.is_file() {
                    return Ok(None);
                }
                read_limited(File::open(path)?, limit).map(Some)
            }
        }
    }
}

impl Source {
    fn open(path: &Path, base: bool) -> Result<Self> {
        if path.is_dir() {
            if base {
                return Err("--base requires a vanilla 1.7.10 client JAR".into());
            }
            return Ok(Self::Directory(path.canonicalize()?));
        }
        let mut file = File::open(path)?;
        if base {
            // S01/S05 identify this specific reference client by the digest of the local JAR.
            let mut hasher = Sha1::new();
            let mut buffer = [0; 65536];
            loop {
                let count = file.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                hasher.update(&buffer[..count]);
            }
            if hasher.finalize().as_slice() != CLIENT_SHA1 {
                return Err("expected vanilla 1.7.10 client JAR (S05 SHA-1 mismatch)".into());
            }
            file.rewind()?;
        }
        Ok(Self::Archive(Box::new(ZipArchive::new(file)?)))
    }
}

pub fn validate_name(name: &str) -> Result<()> {
    if name.contains(['\\', ':'])
        || name.chars().any(char::is_control)
        || name.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err("invalid resource path".into());
    }
    Ok(())
}

fn read_limited(reader: impl Read, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(format!("resource exceeds {limit} bytes").into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_absolute_and_parent_paths() {
        for name in ["/path", "../file", "a/../b", "C:/file", "a\\b", "a//b"] {
            assert!(validate_name(name).is_err());
        }
        assert!(validate_name("assets/minecraft/textures/blocks/stone.png").is_ok());
    }
    #[test]
    fn limits_expanded_bytes() {
        assert_eq!(read_limited(&b"abc"[..], 3).unwrap(), b"abc");
        assert!(read_limited(&b"abcd"[..], 3).is_err());
    }
}
