//! Player files as vanilla 1.7.10 keeps them: `<world>/playerdata/<uuid>.dat`,
//! a gzip-compressed NBT compound (D10).
//!
//! Only the position tags are used. Every other tag (inventory, health,
//! abilities, tags of mods) is kept from the file and written back.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use fastnbt::Value;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;

use super::{invalid_data, with_path};

type Compound = HashMap<String, Value>;

/// What the server uses of a player file, and the rest of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerData {
    /// Feet position.
    pub pos: Option<(f64, f64, f64)>,
    pub rotation: (f32, f32),
    pub on_ground: bool,
    pub fall_distance: f32,
    /// Every tag as read, the ones above included.
    rest: Compound,
}

/// The store of player files in one world.
#[derive(Clone, Debug)]
pub struct PlayerFiles {
    dir: PathBuf,
}

impl PlayerFiles {
    pub fn new(world: &Path) -> Self {
        Self {
            dir: world.join("playerdata"),
        }
    }

    fn path(&self, uuid: &str) -> PathBuf {
        self.dir.join(format!("{uuid}.dat"))
    }

    /// The player's file; `None` for a player without one.
    pub fn load(&self, uuid: &str) -> io::Result<Option<PlayerData>> {
        let path = self.path(uuid);
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(with_path(&path, error)),
        };
        let read = || {
            let mut bytes = Vec::new();
            GzDecoder::new(file)
                .take(16 << 20)
                .read_to_end(&mut bytes)?;
            let rest: Compound =
                fastnbt::from_bytes(&bytes).map_err(|error| invalid_data(error.to_string()))?;
            Ok(PlayerData::from_tags(rest))
        };
        read().map(Some).map_err(|error| with_path(&path, error))
    }

    /// Writes the file as vanilla does: to `<uuid>.dat.tmp`, then over the
    /// old file.
    pub fn save(&self, uuid: &str, data: &PlayerData) -> io::Result<()> {
        let path = self.path(uuid);
        let temporary = self.dir.join(format!("{uuid}.dat.tmp"));
        let write = || {
            fs::create_dir_all(&self.dir)?;
            let nbt = fastnbt::to_bytes(&data.to_tags(uuid))
                .map_err(|error| invalid_data(error.to_string()))?;
            let mut gzip = GzEncoder::new(File::create(&temporary)?, Compression::default());
            gzip.write_all(&nbt)?;
            gzip.finish()?.sync_all()?;
            fs::rename(&temporary, &path)
        };
        write().map_err(|error| with_path(&path, error))
    }
}

impl PlayerData {
    fn from_tags(rest: Compound) -> Self {
        let doubles = |name: &str| match rest.get(name) {
            Some(Value::List(items)) => items
                .iter()
                .map(|item| match item {
                    Value::Double(value) if value.is_finite() => Some(*value),
                    _ => None,
                })
                .collect::<Option<Vec<f64>>>(),
            _ => None,
        };
        let pos = doubles("Pos")
            .filter(|pos| pos.len() == 3)
            .map(|pos| (pos[0], pos[1], pos[2]));
        let rotation = match rest.get("Rotation") {
            Some(Value::List(items)) => match items.as_slice() {
                [Value::Float(yaw), Value::Float(pitch)]
                    if yaw.is_finite() && pitch.is_finite() =>
                {
                    (*yaw, *pitch)
                }
                _ => (0.0, 0.0),
            },
            _ => (0.0, 0.0),
        };
        let on_ground = matches!(rest.get("OnGround"), Some(Value::Byte(value)) if *value != 0);
        let fall_distance = match rest.get("FallDistance") {
            Some(Value::Float(value)) if value.is_finite() => *value,
            _ => 0.0,
        };
        Self {
            pos,
            rotation,
            on_ground,
            fall_distance,
            rest,
        }
    }

    /// A new player's data: only what the server knows.
    pub fn new(
        pos: (f64, f64, f64),
        rotation: (f32, f32),
        on_ground: bool,
        fall_distance: f32,
    ) -> Self {
        Self {
            pos: Some(pos),
            rotation,
            on_ground,
            fall_distance,
            rest: Compound::new(),
        }
    }

    /// Takes every tag of `file` (read later than this data was made) but
    /// keeps the position tags of this data.
    pub fn keep_tags_of(&mut self, file: PlayerData) {
        self.rest = file.rest;
    }

    /// The tags to write: the file's own, with the position tags (and, for
    /// a new file, the identity tags vanilla writes) set.
    fn to_tags(&self, uuid: &str) -> Compound {
        let mut tags = self.rest.clone();
        if let Some((x, y, z)) = self.pos {
            tags.insert(
                "Pos".into(),
                Value::List(vec![Value::Double(x), Value::Double(y), Value::Double(z)]),
            );
        }
        tags.insert(
            "Rotation".into(),
            Value::List(vec![
                Value::Float(self.rotation.0),
                Value::Float(self.rotation.1),
            ]),
        );
        tags.insert("OnGround".into(), Value::Byte(i8::from(self.on_ground)));
        tags.insert("FallDistance".into(), Value::Float(self.fall_distance));
        tags.entry("Motion".into()).or_insert_with(|| {
            Value::List(vec![
                Value::Double(0.0),
                Value::Double(0.0),
                Value::Double(0.0),
            ])
        });
        tags.entry("Dimension".into()).or_insert(Value::Int(0));
        if let Some((most, least)) = uuid_halves(uuid) {
            tags.entry("UUIDMost".into()).or_insert(Value::Long(most));
            tags.entry("UUIDLeast".into()).or_insert(Value::Long(least));
        }
        tags
    }
}

/// The two Longs vanilla stores a UUID as.
fn uuid_halves(uuid: &str) -> Option<(i64, i64)> {
    let hex: String = uuid.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 {
        return None;
    }
    let most = u64::from_str_radix(&hex[..16], 16).ok()?;
    let least = u64::from_str_radix(&hex[16..], 16).ok()?;
    Some((most as i64, least as i64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_unknown_tags_and_rewrites_position() {
        let dir = std::env::temp_dir().join(format!("ferrite playerdata {}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let files = PlayerFiles::new(&dir);
        let uuid = "045c9d41-be6f-37d0-b9ee-6839104f8ddd";
        assert_eq!(files.load(uuid).unwrap(), None);

        // A vanilla-like file with tags the server does not know.
        let mut tags = Compound::new();
        tags.insert("Health".into(), Value::Short(20));
        tags.insert(
            "ModData".into(),
            Value::Compound(HashMap::from([("Mana".into(), Value::Int(7))])),
        );
        tags.insert(
            "Pos".into(),
            Value::List(vec![
                Value::Double(1.5),
                Value::Double(4.0),
                Value::Double(-2.5),
            ]),
        );
        let data = PlayerData::from_tags(tags);
        files.save(uuid, &data).unwrap();
        let mut loaded = files.load(uuid).unwrap().unwrap();
        assert_eq!(loaded.pos, Some((1.5, 4.0, -2.5)));

        loaded.pos = Some((472.596, 4.0, -539.27));
        loaded.rotation = (252.45, 19.2);
        loaded.on_ground = true;
        files.save(uuid, &loaded).unwrap();
        files.save(uuid, &loaded).unwrap(); // a second save changes nothing
        let again = files.load(uuid).unwrap().unwrap();
        assert_eq!(again.pos, Some((472.596, 4.0, -539.27)));
        assert_eq!(again.rotation, (252.45, 19.2));
        assert!(again.on_ground);
        assert_eq!(again.rest.get("Health"), Some(&Value::Short(20)));
        assert_eq!(
            again.rest.get("ModData"),
            Some(&Value::Compound(HashMap::from([(
                "Mana".into(),
                Value::Int(7)
            )])))
        );
        // The vanilla UUID of FerriteDev, as its own file stores it.
        assert_eq!(
            again.rest.get("UUIDMost"),
            Some(&Value::Long(314_298_979_702_486_992))
        );
        assert_eq!(
            again.rest.get("UUIDLeast"),
            Some(&Value::Long(-5_048_983_537_939_673_635))
        );
        assert!(
            !dir.join("playerdata")
                .join(format!("{uuid}.dat.tmp"))
                .exists()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeps_tags_of_a_file_read_later() {
        let mut tags = Compound::new();
        tags.insert("Health".into(), Value::Short(9));
        tags.insert(
            "Pos".into(),
            Value::List(vec![
                Value::Double(0.0),
                Value::Double(0.0),
                Value::Double(0.0),
            ]),
        );
        let file = PlayerData::from_tags(tags);
        let mut data = PlayerData::new((5.5, 4.0, -2.5), (90.0, 0.0), true, 0.0);
        data.keep_tags_of(file);
        let written = data.to_tags("045c9d41-be6f-37d0-b9ee-6839104f8ddd");
        assert_eq!(written.get("Health"), Some(&Value::Short(9)));
        assert_eq!(
            written.get("Pos"),
            Some(&Value::List(vec![
                Value::Double(5.5),
                Value::Double(4.0),
                Value::Double(-2.5)
            ]))
        );
    }
}
