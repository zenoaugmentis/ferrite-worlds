use std::error::Error;
use std::fs::{self, File};
use std::path::Path;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

// Stage both outputs before replacing either. Serialize exporters for a game directory.
// The index is published last; if that rename fails, restore the previous image.
pub fn save_pair(
    game_dir: &Path,
    names: [&str; 2],
    write: impl FnOnce(&Path, &Path) -> Result<()>,
) -> Result<()> {
    let dir = game_dir.join("generated");
    fs::create_dir_all(&dir)?;
    if !dir.canonicalize()?.starts_with(game_dir.canonicalize()?) {
        return Err("generated directory escapes game directory".into());
    }
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join(".export.lock"))?;
    lock.try_lock()?;
    let staging = dir.join(format!(".stage-{}", std::process::id()));
    fs::create_dir(&staging)?;
    let [image, index] = names.map(|name| dir.join(name));
    let [new_image, new_index] = names.map(|name| staging.join(name));
    let backup = staging.join("previous.png");
    let result = (|| -> Result<()> {
        write(&new_image, &new_index)?;
        for path in [&image, &index] {
            if path.try_exists()? && !path.symlink_metadata()?.is_file() {
                return Err("export destination is not a regular file".into());
            }
        }
        let replacing = image.try_exists()?;
        if replacing {
            fs::rename(&image, &backup)?;
        }
        if let Err(error) =
            fs::rename(&new_image, &image).and_then(|()| fs::rename(&new_index, &index))
        {
            if replacing {
                fs::rename(&backup, &image)?;
            } else if image.try_exists()? {
                fs::remove_file(&image)?;
            }
            return Err(error.into());
        }
        Ok(())
    })();
    // Retain the backup if rollback itself failed.
    if result.is_ok() || !backup.try_exists()? {
        fs::remove_dir_all(&staging)?;
    }
    result
}
