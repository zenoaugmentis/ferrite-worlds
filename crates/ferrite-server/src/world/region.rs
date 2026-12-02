use std::io::{self, Read, Seek, SeekFrom};

use flate2::read::{GzDecoder, ZlibDecoder};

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
