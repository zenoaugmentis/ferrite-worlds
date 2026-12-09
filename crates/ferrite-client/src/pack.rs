use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use zip::{ZipArchive, result::ZipError};

pub enum Source {
    Archive(Box<ZipArchive<File>>),
    Directory(PathBuf),
}

impl Source {
    pub fn open(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        if path.is_dir() {
            return Ok(Self::Directory(path.canonicalize()?));
        }
        Ok(Self::Archive(Box::new(ZipArchive::new(File::open(path)?)?)))
    }

    pub fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>, Box<dyn std::error::Error>> {
        match self {
            Self::Archive(archive) => match archive.by_name(name) {
                Ok(mut entry) if entry.is_file() => {
                    let mut bytes = Vec::new();
                    entry.read_to_end(&mut bytes)?;
                    Ok(Some(bytes))
                }
                Ok(_) | Err(ZipError::FileNotFound) => Ok(None),
                Err(error) => Err(error.into()),
            },
            Self::Directory(root) => {
                if name.contains(['\x5c', ':'])
                    || name.split('/').any(|part| matches!(part, "" | "." | ".."))
                {
                    return Err(
                        io::Error::new(io::ErrorKind::InvalidInput, "invalid asset path").into(),
                    );
                }
                let path = match root.join(name).canonicalize() {
                    Ok(path) => path,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                    Err(error) => return Err(error.into()),
                };
                if !path.starts_with(&*root) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "asset path escapes pack root",
                    )
                    .into());
                }
                if !path.is_file() {
                    return Ok(None);
                }
                Ok(Some(fs::read(path)?))
            }
        }
    }
}
