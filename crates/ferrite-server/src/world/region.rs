use std::io::{self, Read, Seek, SeekFrom, Write};

use flate2::Compression;
use flate2::read::{GzDecoder, ZlibDecoder};
use flate2::write::ZlibEncoder;

use super::invalid_data;

const SECTOR_SIZE: u64 = 4096;
const HEADER_SIZE: u64 = 2 * SECTOR_SIZE;
const REGION_WIDTH: i32 = 32;
const MAX_NBT_BYTES: u64 = 16 * 1024 * 1024;

pub(super) fn filename(chunk_x: i32, chunk_z: i32) -> String {
    let x = chunk_x.div_euclid(REGION_WIDTH);
    let z = chunk_z.div_euclid(REGION_WIDTH);
    format!("r.{x}.{z}.mca")
}

pub(super) fn read_chunk(
    mut file: impl Read + Seek,
    chunk_x: i32,
    chunk_z: i32,
) -> io::Result<Option<Vec<u8>>> {
    let file_size = file.seek(SeekFrom::End(0))?;
    if file_size < HEADER_SIZE {
        return Err(invalid_data("truncated Anvil region header"));
    }

    file.seek(SeekFrom::Start(0))?;
    let mut locations = [0; SECTOR_SIZE as usize];
    file.read_exact(&mut locations)?;
    let x = chunk_x.rem_euclid(REGION_WIDTH);
    let z = chunk_z.rem_euclid(REGION_WIDTH);
    let requested_slot = (x + z * REGION_WIDTH) as usize;
    let mut allocation = None;
    let mut allocations = Vec::new();
    for (slot, &entry) in locations.as_chunks::<4>().0.iter().enumerate() {
        let location = u32::from_be_bytes(entry);
        if location == 0 {
            continue;
        }
        let start = location >> 8;
        let count = location & 0xff;
        let end = start + count;
        if start < 2 || count == 0 || u64::from(end) * SECTOR_SIZE > file_size {
            return Err(invalid_data(format!(
                "invalid Anvil location at slot {slot}"
            )));
        }
        allocations.push((start, end));
        if slot == requested_slot {
            allocation = Some((start, count));
        }
    }
    allocations.sort_unstable();
    if allocations.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        return Err(invalid_data("overlapping Anvil sector allocations"));
    }

    let Some((offset, count)) = allocation else {
        return Ok(None);
    };
    file.seek(SeekFrom::Start(u64::from(offset) * SECTOR_SIZE))?;
    let mut prefix = [0; 5];
    file.read_exact(&mut prefix)?;
    let length = u32::from_be_bytes([prefix[0], prefix[1], prefix[2], prefix[3]]);
    let capacity = u64::from(count) * SECTOR_SIZE;
    if length <= 1 || u64::from(length) + 4 > capacity {
        return Err(invalid_data("invalid Anvil chunk length"));
    }

    let mut body = vec![0; (length - 1) as usize];
    file.read_exact(&mut body)?;
    let nbt = match prefix[4] {
        1 => decompress(GzDecoder::new(body.as_slice()))?,
        2 => decompress(ZlibDecoder::new(body.as_slice()))?,
        codec => {
            return Err(invalid_data(format!(
                "unsupported Anvil compression {codec}"
            )));
        }
    };
    Ok(Some(nbt))
}

/// Writes one chunk's NBT (zlib) into a region file the way vanilla 1.7.10's
/// `RegionFile.write` does: in place when it needs exactly the sectors it
/// has, else in the first free run large enough, else appended. The
/// header's timestamp is set to `timestamp` (seconds).
pub(super) fn write_chunk(
    mut file: impl Read + Write + Seek,
    chunk_x: i32,
    chunk_z: i32,
    nbt: &[u8],
    timestamp: u32,
) -> io::Result<()> {
    let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
    zlib.write_all(nbt)?;
    let body = zlib.finish()?;
    // Vanilla's count: one sector more when the data fills its last one.
    let needed = (body.len() + 5) / SECTOR_SIZE as usize + 1;
    if needed >= 256 {
        return Err(invalid_data("chunk needs 1 MiB or more in its region"));
    }
    let needed = needed as u32;

    // A new or short file gets a header; a file not ending on a sector
    // boundary is padded, as vanilla does on opening it.
    let mut size = file.seek(SeekFrom::End(0))?;
    if size < HEADER_SIZE {
        file.write_all(&vec![0; (HEADER_SIZE - size) as usize])?;
        size = HEADER_SIZE;
    }
    if size % SECTOR_SIZE != 0 {
        let pad = SECTOR_SIZE - size % SECTOR_SIZE;
        file.write_all(&vec![0; pad as usize])?;
        size += pad;
    }
    let sectors = (size / SECTOR_SIZE) as usize;

    file.seek(SeekFrom::Start(0))?;
    let mut locations = [0; SECTOR_SIZE as usize];
    file.read_exact(&mut locations)?;
    let slot = (chunk_x.rem_euclid(REGION_WIDTH) + chunk_z.rem_euclid(REGION_WIDTH) * REGION_WIDTH)
        as usize;
    let mut free = vec![true; sectors];
    free[0] = false;
    free[1] = false;
    let mut own = (0, 0);
    for (index, &entry) in locations.as_chunks::<4>().0.iter().enumerate() {
        let location = u32::from_be_bytes(entry);
        let (start, count) = ((location >> 8) as usize, (location & 0xff) as usize);
        if location == 0 || start + count > sectors {
            continue;
        }
        if index == slot {
            own = (start as u32, count as u32);
        }
        free[start..start + count].fill(false);
    }

    let start = if own.0 != 0 && own.1 == needed {
        own.0
    } else {
        if own.0 != 0 {
            free[own.0 as usize..(own.0 + own.1) as usize].fill(true);
        }
        let mut run = None;
        let mut length = 0;
        for (index, &is_free) in free.iter().enumerate() {
            if is_free {
                length += 1;
                if length == needed as usize {
                    run = Some(index + 1 - length);
                    break;
                }
            } else {
                length = 0;
            }
        }
        match run {
            Some(start) => start as u32,
            None => {
                file.seek(SeekFrom::Start(size))?;
                file.write_all(&vec![0; needed as usize * SECTOR_SIZE as usize])?;
                sectors as u32
            }
        }
    };

    file.seek(SeekFrom::Start(u64::from(start) * SECTOR_SIZE))?;
    file.write_all(&((body.len() + 1) as u32).to_be_bytes())?;
    file.write_all(&[2])?;
    file.write_all(&body)?;
    file.seek(SeekFrom::Start(slot as u64 * 4))?;
    file.write_all(&(start << 8 | needed).to_be_bytes())?;
    file.seek(SeekFrom::Start(SECTOR_SIZE + slot as u64 * 4))?;
    file.write_all(&timestamp.to_be_bytes())?;
    file.flush()
}

pub(super) fn read_level(file: impl Read) -> io::Result<Vec<u8>> {
    decompress(GzDecoder::new(file))
}

fn decompress(reader: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(MAX_NBT_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_NBT_BYTES {
        return Err(invalid_data("uncompressed NBT exceeds 16 MiB"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use flate2::Compression;
    use flate2::write::{GzEncoder, ZlibEncoder};

    use super::*;

    fn region(codec: u8, body: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0; 3 * SECTOR_SIZE as usize];
        let entry = (3 + 30 * 32) * 4;
        bytes[entry..entry + 4].copy_from_slice(&[0, 0, 2, 1]);
        let start = HEADER_SIZE as usize;
        bytes[start..start + 4].copy_from_slice(&((body.len() + 1) as u32).to_be_bytes());
        bytes[start + 4] = codec;
        bytes[start + 5..start + 5 + body.len()].copy_from_slice(body);
        bytes
    }

    #[test]
    fn reads_legacy_codecs_and_negative_slots() {
        let payload = b"test NBT bytes";
        let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
        let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
        gzip.write_all(payload).unwrap();
        zlib.write_all(payload).unwrap();
        assert_eq!(filename(3, -2), "r.0.-1.mca");
        assert_eq!(filename(-33, 32), "r.-2.1.mca");
        for (codec, body) in [(1, gzip.finish().unwrap()), (2, zlib.finish().unwrap())] {
            let bytes = region(codec, &body);
            assert_eq!(
                read_chunk(Cursor::new(&bytes), 3, -2).unwrap().as_deref(),
                Some(payload.as_slice())
            );
            assert_eq!(read_chunk(Cursor::new(&bytes), 4, -2).unwrap(), None);
        }
    }

    #[test]
    fn writes_in_place_relocates_and_appends_like_vanilla() {
        let mut file = Cursor::new(Vec::new());
        write_chunk(&mut file, 3, -2, b"first", 7).unwrap();
        // A new file: header plus one sector, chunk in sector 2.
        assert_eq!(file.get_ref().len(), 3 * SECTOR_SIZE as usize);
        let slot = (3 + 30 * 32) * 4;
        assert_eq!(&file.get_ref()[slot..slot + 4], &[0, 0, 2, 1]);
        let stamp = SECTOR_SIZE as usize + slot;
        assert_eq!(&file.get_ref()[stamp..stamp + 4], &7u32.to_be_bytes());
        write_chunk(&mut file, 4, -2, b"second", 8).unwrap();
        assert_eq!(read_chunk(&mut file, 3, -2).unwrap().unwrap(), b"first");

        // Same size: rewritten in place.
        write_chunk(&mut file, 3, -2, b"again", 9).unwrap();
        assert_eq!(&file.get_ref()[slot..slot + 4], &[0, 0, 2, 1]);
        assert_eq!(read_chunk(&mut file, 3, -2).unwrap().unwrap(), b"again");

        // Larger (incompressible, two sectors): its old sector is freed
        // and the chunk is appended, as no free run of two exists.
        let mut state = 0x9e37_79b9_u32;
        let big: Vec<u8> = (0..6000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect();
        write_chunk(&mut file, 3, -2, &big, 10).unwrap();
        assert_eq!(&file.get_ref()[slot..slot + 4], &[0, 0, 4, 2]);
        assert_eq!(read_chunk(&mut file, 3, -2).unwrap().unwrap(), big);
        // A third chunk takes the freed sector 2.
        write_chunk(&mut file, 5, -2, b"third", 11).unwrap();
        let slot5 = (5 + 30 * 32) * 4;
        assert_eq!(&file.get_ref()[slot5..slot5 + 4], &[0, 0, 2, 1]);
        for (x, nbt) in [
            (3, big.as_slice()),
            (4, b"second".as_slice()),
            (5, b"third".as_slice()),
        ] {
            assert_eq!(read_chunk(&mut file, x, -2).unwrap().unwrap(), nbt);
        }
    }

    #[test]
    fn rejects_invalid_region_layout_and_compression() {
        let mut overlapping = region(2, &[1]);
        overlapping[..4].copy_from_slice(&[0, 0, 2, 1]);
        let mut length_overflow = region(2, &[1]);
        let start = HEADER_SIZE as usize;
        length_overflow[start..start + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        for malformed in [
            vec![0; start - 1],
            overlapping,
            length_overflow,
            region(3, &[1]),
        ] {
            assert_eq!(
                read_chunk(Cursor::new(malformed), 3, -2)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidData
            );
        }
    }
}
