//! Witch hut occupant. Persisted as a Witch entity in the chunk's Entities list.
use super::Columns;
use fastnbt::Value;
use md5::{Digest, Md5};

pub(super) fn spawn(c: &mut Columns, x: i32, y: i32, z: i32) {
    // Ensure the chunk is loaded before touching its Entities list.
    c.block(x, y, z);
    // UUID v3, independent of the decoration stream and worker order.
    let name = format!("ferrite:overworld:witch:{}:{x}:{y}:{z}", c.seed);
    let mut uuid = Md5::digest(name.as_bytes());
    uuid[6] = uuid[6] & 0x0f | 0x30;
    uuid[8] = uuid[8] & 0x3f | 0x80;
    let pos = [
        Value::Double(f64::from(x) + 0.5),
        Value::Double(f64::from(y)),
        Value::Double(f64::from(z) + 0.5),
    ];
    let equipment = Value::List(vec![Value::Compound(Default::default()); 5]);
    let drop_chances = Value::List(vec![Value::Float(0.085); 5]);
    let witch = Value::Compound(std::collections::HashMap::from([
        ("id".into(), Value::String("Witch".into())),
        (
            "UUIDMost".into(),
            Value::Long(i64::from_be_bytes(uuid[..8].try_into().unwrap())),
        ),
        (
            "UUIDLeast".into(),
            Value::Long(i64::from_be_bytes(uuid[8..].try_into().unwrap())),
        ),
        ("Pos".into(), Value::List(pos.to_vec())),
        ("Motion".into(), Value::List(vec![Value::Double(0.0); 3])),
        ("Rotation".into(), Value::List(vec![Value::Float(0.0); 2])),
        ("FallDistance".into(), Value::Float(0.0)),
        ("Fire".into(), Value::Short(0)),
        ("Air".into(), Value::Short(300)),
        ("OnGround".into(), Value::Byte(0)),
        ("Dimension".into(), Value::Int(0)),
        ("Invulnerable".into(), Value::Byte(0)),
        ("PortalCooldown".into(), Value::Int(0)),
        ("Health".into(), Value::Short(26)),
        ("HealF".into(), Value::Float(26.0)),
        ("PersistenceRequired".into(), Value::Byte(0)),
        ("HurtTime".into(), Value::Short(0)),
        ("DeathTime".into(), Value::Short(0)),
        ("AttackTime".into(), Value::Short(0)),
        ("AbsorptionAmount".into(), Value::Float(0.0)),
        ("CanPickUpLoot".into(), Value::Byte(0)),
        ("CustomName".into(), Value::String(String::new())),
        ("CustomNameVisible".into(), Value::Byte(0)),
        ("Equipment".into(), equipment),
        ("DropChances".into(), drop_chances),
        ("Leashed".into(), Value::Byte(0)),
        (
            "Attributes".into(),
            Value::List(vec![
                Value::Compound(std::collections::HashMap::from([
                    ("Name".into(), Value::String("generic.maxHealth".into())),
                    ("Base".into(), Value::Double(26.0)),
                ])),
                Value::Compound(std::collections::HashMap::from([
                    (
                        "Name".into(),
                        Value::String("generic.knockbackResistance".into()),
                    ),
                    ("Base".into(), Value::Double(0.0)),
                ])),
                Value::Compound(std::collections::HashMap::from([
                    ("Name".into(), Value::String("generic.movementSpeed".into())),
                    ("Base".into(), Value::Double(0.25)),
                ])),
                Value::Compound(std::collections::HashMap::from([
                    ("Name".into(), Value::String("generic.followRange".into())),
                    ("Base".into(), Value::Double(16.0)),
                ])),
                Value::Compound(std::collections::HashMap::from([
                    ("Name".into(), Value::String("generic.attackDamage".into())),
                    ("Base".into(), Value::Double(2.0)),
                ])),
            ]),
        ),
    ]));
    let chunk = c
        .chunks
        .get_mut(&(x >> 4, z >> 4))
        .expect("witch loaded its chunk");
    let Some(Value::List(entities)) = chunk.level_rest.get_mut("Entities") else {
        unreachable!("generated chunks initialize Entities")
    };
    entities.push(witch);
}
