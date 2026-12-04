//! Play packets for changing blocks (D10): digging, placing, the held item
//! and the creative inventory from the client; Block Change, Multi Block
//! Change and Effect to it. Layouts follow vanilla 1.7.10 and the D10
//! capture (`docs/D10.md`).

use crate::{DecodeError, PayloadReader, PayloadWriter, encode_frame, write_varint};

pub const PLAYER_DIGGING_ID: i32 = 0x07;
pub const BLOCK_PLACEMENT_ID: i32 = 0x08;
pub const HELD_ITEM_CHANGE_ID: i32 = 0x09;
pub const ENTITY_ACTION_ID: i32 = 0x0b;
pub const CREATIVE_INVENTORY_ACTION_ID: i32 = 0x10;

pub const MULTI_BLOCK_CHANGE_ID: i32 = 0x22;
pub const BLOCK_CHANGE_ID: i32 = 0x23;
pub const EFFECT_ID: i32 = 0x28;

/// Effect 2001: block break particles and sound; data is `id | meta << 12`.
pub const EFFECT_BLOCK_BREAK: i32 = 2001;

/// An item stack as protocol 5 carries it. The NBT stays gzip-compressed,
/// as on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemStack {
    pub id: i16,
    pub count: i8,
    pub damage: i16,
    pub nbt: Option<Vec<u8>>,
}

/// Reads a slot: `Short id` (-1 empty), then `Byte count, Short damage,
/// Short NBT length` (-1 none) and the NBT bytes.
fn read_slot(reader: &mut PayloadReader<'_>) -> Result<Option<ItemStack>, DecodeError> {
    let id = reader.short()?;
    if id < 0 {
        return Ok(None);
    }
    let count = reader.byte()?;
    let damage = reader.short()?;
    let length = reader.short()?;
    let nbt = if length < 0 {
        None
    } else {
        Some(reader.bytes(length as usize)?.to_vec())
    };
    Ok(Some(ItemStack {
        id,
        count,
        damage,
        nbt,
    }))
}

/// C→S `0x07` Player Digging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Digging {
    /// 0 started, 1 cancelled, 2 finished, 3/4 drop, 5 release use.
    pub status: u8,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub face: u8,
}

pub fn decode_digging(payload: &[u8]) -> Result<Digging, DecodeError> {
    let mut reader = PayloadReader::new(payload);
    let digging = Digging {
        status: reader.unsigned_byte()?,
        x: reader.int()?,
        y: i32::from(reader.unsigned_byte()?),
        z: reader.int()?,
        face: reader.unsigned_byte()?,
    };
    reader.finish()?;
    Ok(digging)
}

/// C→S `0x08` Player Block Placement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    /// Face 0..=5; 255 means "use the item, no block".
    pub direction: u8,
    pub held: Option<ItemStack>,
    /// Where the face was hit, in sixteenths.
    pub cursor: (u8, u8, u8),
}

pub fn decode_placement(payload: &[u8]) -> Result<Placement, DecodeError> {
    let mut reader = PayloadReader::new(payload);
    let placement = Placement {
        x: reader.int()?,
        y: i32::from(reader.unsigned_byte()?),
        z: reader.int()?,
        direction: reader.unsigned_byte()?,
        held: read_slot(&mut reader)?,
        cursor: (
            reader.unsigned_byte()?,
            reader.unsigned_byte()?,
            reader.unsigned_byte()?,
        ),
    };
    reader.finish()?;
    Ok(placement)
}

/// C→S `0x09` Held Item Change: the hotbar slot.
pub fn decode_held_item(payload: &[u8]) -> Result<i16, DecodeError> {
    let mut reader = PayloadReader::new(payload);
    let slot = reader.short()?;
    reader.finish()?;
    Ok(slot)
}

/// C→S `0x0B` Entity Action: `Int entity, Byte action, Int jump boost`.
/// Action 1 starts sneaking, 2 stops.
pub fn decode_entity_action(payload: &[u8]) -> Result<u8, DecodeError> {
    let mut reader = PayloadReader::new(payload);
    let _entity = reader.int()?;
    let action = reader.unsigned_byte()?;
    let _jump_boost = reader.int()?;
    reader.finish()?;
    Ok(action)
}

/// C→S `0x10` Creative Inventory Action: a window slot and its new stack.
pub fn decode_creative_action(payload: &[u8]) -> Result<(i16, Option<ItemStack>), DecodeError> {
    let mut reader = PayloadReader::new(payload);
    let slot = reader.short()?;
    let stack = read_slot(&mut reader)?;
    reader.finish()?;
    Ok((slot, stack))
}

/// S→C `0x23` Block Change: `Int x, UByte y, Int z, VarInt block, UByte meta`.
pub fn encode_block_change(x: i32, y: i32, z: i32, id: u16, meta: u8) -> Vec<u8> {
    let mut payload = PayloadWriter::new()
        .int(x)
        .unsigned_byte(y as u8)
        .int(z)
        .into_bytes();
    write_varint(&mut payload, i32::from(id));
    payload.push(meta);
    encode_frame(BLOCK_CHANGE_ID, &payload)
}

/// One record of a Multi Block Change, in chunk-local coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockRecord {
    pub x: u8,
    pub y: u8,
    pub z: u8,
    pub id: u16,
    pub meta: u8,
}

/// S→C `0x22` Multi Block Change: `Int chunk x, Int chunk z, Short count,
/// Int data length` and per record `Short (x<<12 | z<<8 | y), Short
/// (id<<4 | meta)`.
pub fn encode_multi_block_change(chunk_x: i32, chunk_z: i32, records: &[BlockRecord]) -> Vec<u8> {
    let count = i16::try_from(records.len()).expect("too many block records");
    let mut payload = PayloadWriter::new()
        .int(chunk_x)
        .int(chunk_z)
        .short(count)
        .int(i32::from(count) * 4)
        .into_bytes();
    for record in records {
        let position =
            u16::from(record.x & 15) << 12 | u16::from(record.z & 15) << 8 | u16::from(record.y);
        payload.extend(position.to_be_bytes());
        payload.extend(((record.id & 0x0fff) << 4 | u16::from(record.meta & 15)).to_be_bytes());
    }
    encode_frame(MULTI_BLOCK_CHANGE_ID, &payload)
}

/// S→C `0x28` Effect: `Int id, Int x, UByte y, Int z, Int data, Bool
/// disable relative volume`.
pub fn encode_effect(id: i32, x: i32, y: i32, z: i32, data: i32) -> Vec<u8> {
    let payload = PayloadWriter::new()
        .int(id)
        .int(x)
        .unsigned_byte(y as u8)
        .int(z)
        .int(data)
        .boolean(false)
        .into_bytes();
    encode_frame(EFFECT_ID, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    fn payload(frame: &[u8], id: i32) -> Vec<u8> {
        let mut decoder = crate::FrameDecoder::new(1 << 20);
        decoder.feed(frame);
        let frame = decoder.next_frame().unwrap().unwrap();
        assert_eq!(frame.id, id);
        frame.payload.to_vec()
    }

    /// Payloads from the vanilla 1.7.10 capture of D10.
    #[test]
    fn decodes_the_vanilla_client_packets() {
        assert_eq!(
            decode_digging(&hex("00000001de04fffffde602")).unwrap(),
            Digging {
                status: 0,
                x: 478,
                y: 4,
                z: -538,
                face: 2
            }
        );
        assert_eq!(
            decode_digging(&hex("02000001e004fffffde201"))
                .unwrap()
                .status,
            2
        );
        let placement = decode_placement(&hex("000001e003fffffde2010001400000ffff0b100e")).unwrap();
        assert_eq!(
            placement,
            Placement {
                x: 480,
                y: 3,
                z: -542,
                direction: 1,
                held: Some(ItemStack {
                    id: 1,
                    count: 64,
                    damage: 0,
                    nbt: None
                }),
                cursor: (11, 16, 14),
            }
        );
        let air = decode_placement(&hex("ffffffffffffffffffffffff000000")).unwrap();
        assert_eq!((air.direction, air.held), (255, None));
        assert_eq!(decode_held_item(&hex("0004")).unwrap(), 4);
        assert!(decode_entity_action(&hex("0000000701")).is_err());
        assert_eq!(decode_entity_action(&hex("000000070100000000")).unwrap(), 1);
        let (slot, stack) = decode_creative_action(&hex("0024000140000affff")).unwrap();
        assert_eq!(slot, 36);
        assert_eq!(stack.unwrap().damage, 10);
        assert_eq!(
            decode_creative_action(&hex("0024ffff")).unwrap(),
            (36, None)
        );
        assert!(decode_digging(&hex("00000001de04fffffde60200")).is_err());
    }

    #[test]
    fn encodes_block_changes_as_vanilla() {
        // Vanilla's Block Change for the planks broken at (478, 4, -538)
        // and the stone placed at (480, 4, -542).
        assert_eq!(
            payload(&encode_block_change(478, 4, -538, 0, 0), BLOCK_CHANGE_ID),
            hex("000001de04fffffde60000")
        );
        assert_eq!(
            payload(&encode_block_change(480, 4, -542, 1, 0), BLOCK_CHANGE_ID),
            hex("000001e004fffffde20100")
        );
        // VarInt block IDs above 127 take two bytes.
        assert_eq!(
            payload(&encode_block_change(0, 255, 0, 175, 3), BLOCK_CHANGE_ID),
            hex("00000000ff00000000af0103")
        );
        let records = [
            BlockRecord {
                x: 14,
                y: 4,
                z: 2,
                id: 0,
                meta: 0,
            },
            BlockRecord {
                x: 15,
                y: 70,
                z: 15,
                id: 1,
                meta: 2,
            },
        ];
        assert_eq!(
            payload(
                &encode_multi_block_change(29, -34, &records),
                MULTI_BLOCK_CHANGE_ID
            ),
            hex("0000001dffffffde000200000008e2040000ff460012")
        );
        assert_eq!(
            payload(&encode_effect(2001, 478, 4, -538, 5), EFFECT_ID),
            hex("000007d1000001de04fffffde60000000500")
        );
    }
}
