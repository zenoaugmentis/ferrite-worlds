use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{ImageFormat, Rgba, RgbaImage};
use serde_json::{Value, json};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const APPLE: &str = "assets/minecraft/textures/items/apple.png";
const STONE: &str = "assets/minecraft/textures/blocks/stone.png";
const CLOCK: &str = "assets/minecraft/textures/items/clock.png";
const COMPASS: &str = "assets/minecraft/textures/items/compass.png";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("ferrite-d19-{}-{id}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn folder(&self, name: &str, format: u32) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.join("assets/minecraft/textures/blocks")).unwrap();
        fs::create_dir_all(path.join("assets/minecraft/textures/items")).unwrap();
        let meta = json!({"pack":{"pack_format":format,"description":"D19 test"}});
        fs::write(path.join("pack.mcmeta"), meta.to_string()).unwrap();
        path
    }

    fn atlas(&self, paths: &str) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ferrite-client"));
        cmd.arg("--atlas").arg(&self.0).arg(paths);
        cmd
    }

    fn read_atlas(&self) -> (RgbaImage, Value) {
        let dir = self.0.join("generated");
        let index: Value =
            serde_json::from_slice(&fs::read(dir.join("atlas.json")).unwrap()).unwrap();
        let image = image::open(dir.join("atlas.png")).unwrap().into_rgba8();
        assert_eq!(index["width"], image.width());
        assert_eq!(index["height"], image.height());
        (image, index)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(cmd: &mut Command) -> Output {
    let output = cmd.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn strip() -> RgbaImage {
    RgbaImage::from_fn(2, 4, |_, y| {
        if y < 2 {
            Rgba([255, 0, 0, 255])
        } else {
            Rgba([0, 255, 0, 128])
        }
    })
}

#[test]
fn prioritizes_zip_and_skips_broken_root_metadata_without_logging_local_paths() {
    let temp = Scratch::new();
    let low = temp.folder("base", 1);
    RgbaImage::from_pixel(2, 2, Rgba([10, 20, 30, 255]))
        .save(low.join(STONE))
        .unwrap();
    let high = temp.0.join("override.zip");
    let mut archive = ZipWriter::new(File::create(&high).unwrap());
    archive
        .start_file("pack.mcmeta", SimpleFileOptions::default())
        .unwrap();
    archive
        .write_all(br#"{"pack":{"pack_format":2,"description":"test"}}"#)
        .unwrap();
    archive
        .start_file(APPLE, SimpleFileOptions::default())
        .unwrap();
    let mut data = Cursor::new(Vec::new());
    strip().write_to(&mut data, ImageFormat::Png).unwrap();
    archive.write_all(data.get_ref()).unwrap();
    archive.finish().unwrap();
    RgbaImage::new(1, 1).save(low.join(APPLE)).unwrap();
    let broken = temp.folder("bad", 1);
    fs::write(broken.join("pack.mcmeta"), "{").unwrap();
    let missing = temp.folder("missing", 1);
    fs::remove_file(missing.join("pack.mcmeta")).unwrap();
    let output = run(temp
        .atlas(&format!("{APPLE},{STONE}"))
        .args([low, high, broken, missing]));
    let log =
        String::from_utf8(output.stdout).unwrap() + &String::from_utf8(output.stderr).unwrap();
    assert_eq!(log.matches("skipping pack:").count(), 2);
    assert!(!log.contains(&*temp.0.to_string_lossy()));
    let (png, index) = temp.read_atlas();
    assert_eq!(index["entries"][1]["asset"], STONE);
    assert_eq!(png.get_pixel(0, 0).0, [255, 0, 0, 255]);
    assert_eq!(png.get_pixel(2, 0).0, [10, 20, 30, 255]);
}

#[test]
fn missing_and_corrupt_sprites_do_not_abort_or_reveal_a_lower_texture() {
    let temp = Scratch::new();
    let low = temp.folder("low", 1);
    strip().save(low.join(APPLE)).unwrap();
    RgbaImage::from_pixel(1, 1, Rgba([30, 40, 50, 255]))
        .save(low.join(STONE))
        .unwrap();
    let high = temp.folder("high", 1);
    let list = format!("{APPLE},assets/test/missing.png,{STONE}");
    for (bytes, metadata) in [
        (b"bad png".as_slice(), None),
        (&[][..], Some("{")),
        (&[][..], Some(r#"{"animation":{"frames":[2]}}"#)),
    ] {
        if let Some(meta) = metadata {
            strip().save(high.join(APPLE)).unwrap();
            fs::write(high.join(format!("{APPLE}.mcmeta")), meta).unwrap();
        } else {
            fs::write(high.join(APPLE), bytes).unwrap();
        }
        let out = run(temp.atlas(&list).args([&low, &high]));
        assert_eq!(
            String::from_utf8_lossy(&out.stdout)
                .matches("| placeholder |")
                .count(),
            2
        );
        let (png, index) = temp.read_atlas();
        assert_eq!(index["entries"].as_array().unwrap().len(), 3);
        assert_eq!(png.get_pixel(0, 0).0, [255, 0, 255, 255]);
        assert_eq!(png.get_pixel(16, 0).0, [255, 0, 255, 255]);
        assert_eq!(png.get_pixel(32, 0).0, [30, 40, 50, 255]);
    }
}

#[test]
fn repeated_frames_share_uv_and_dynamic_items_have_no_timer() {
    let temp = Scratch::new();
    let pack = temp.folder("sprites", 1);
    for name in [APPLE, CLOCK, COMPASS] {
        strip().save(pack.join(name)).unwrap();
        let meta = if name == APPLE {
            json!({"animation":{"frames":[1,1,{"index":0,"time":10}]}})
        } else {
            json!({"animation":{}})
        };
        fs::write(pack.join(format!("{name}.mcmeta")), meta.to_string()).unwrap();
    }
    run(temp.atlas(&format!("{APPLE},{CLOCK},{COMPASS}")).arg(pack));
    let (png, index) = temp.read_atlas();
    let entries = index["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 7);
    assert_eq!(png.dimensions(), (12, 2));
    assert_eq!(png.get_pixel(0, 0).0, [0, 255, 0, 128]);
    assert_eq!(entries[0]["uv"], entries[1]["uv"]);
    assert_eq!(entries[2]["ticks"], 10);
    for (entry, kind) in entries[3..]
        .iter()
        .zip(["clock", "clock", "compass", "compass"])
    {
        assert_eq!(entry["dynamic"], kind);
        assert!(entry.get("ticks").is_none());
    }
}

#[test]
fn rejects_a_different_base_before_reading_its_resources() {
    let temp = Scratch::new();
    let path = temp.0.join("different.jar");
    ZipWriter::new(File::create(&path).unwrap())
        .finish()
        .unwrap();
    let result = temp.atlas(STONE).arg("--base").arg(path).output().unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("SHA-1 mismatch"));
}

#[test]
fn failed_export_keeps_the_prior_image() {
    let temp = Scratch::new();
    let pack = temp.folder("pack", 1);
    strip().save(pack.join(APPLE)).unwrap();
    let dir = temp.0.join("generated");
    fs::create_dir_all(dir.join("atlas.json")).unwrap();
    fs::write(dir.join("atlas.png"), "previous").unwrap();
    let result = temp.atlas(APPLE).arg(pack).output().unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("not a regular file"));
    assert_eq!(fs::read(dir.join("atlas.png")).unwrap(), b"previous");
}

#[test]
#[ignore = "set FERRITE_D19_JAR to the local vanilla 1.7.10 client JAR"]
fn s05_reference_atlases() {
    let jar = std::env::var_os("FERRITE_D19_JAR").expect("set FERRITE_D19_JAR");
    let mut archive = ZipArchive::new(File::open(Path::new(&jar)).unwrap()).unwrap();
    for (kind, assets, entry_count) in [("blocks", 349, 556), ("items", 214, 308)] {
        let temp = Scratch::new();
        let prefix = format!("assets/minecraft/textures/{kind}/");
        let names: BTreeSet<_> = archive
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .filter(|name| name.starts_with(&prefix) && name.ends_with(".png"))
            .collect();
        assert_eq!(names.len(), assets);
        let list = names
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(",");
        let out = run(temp.atlas(&list).arg("--base").arg(&jar));
        assert!(
            !String::from_utf8_lossy(&out.stdout).contains("| placeholder |"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let (atlas, index) = temp.read_atlas();
        let entries = index["entries"].as_array().unwrap();
        assert_eq!(entries.len(), entry_count);
        let indexed: BTreeSet<_> = entries
            .iter()
            .map(|e| e["asset"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(indexed, names);
        let mut dynamic = 0;
        for entry in entries {
            let path = entry["asset"].as_str().unwrap();
            let mut bytes = Vec::new();
            archive
                .by_name(path)
                .unwrap()
                .read_to_end(&mut bytes)
                .unwrap();
            let source = image::load_from_memory(&bytes).unwrap().into_rgba8();
            let uv = entry["uv"].as_array().unwrap();
            let offset =
                |i: usize, dim: u32| (uv[i].as_f64().unwrap() * f64::from(dim)).round() as u32;
            let (x, y) = (offset(0, atlas.width()), offset(1, atlas.height()));
            let w = offset(2, atlas.width()) - x;
            let h = offset(3, atlas.height()) - y;
            let frame = entry["frame"].as_u64();
            assert_eq!(w, source.width());
            assert_eq!(h, if frame.is_some() { w } else { source.height() });
            if matches!(path, CLOCK | COMPASS) {
                assert_eq!(
                    entry["dynamic"],
                    if path == CLOCK { "clock" } else { "compass" }
                );
                assert!(entry.get("ticks").is_none());
                dynamic += 1;
            }
            let top = frame.unwrap_or(0) as u32 * w;
            for dy in 0..h {
                for dx in 0..w {
                    assert_eq!(
                        source.get_pixel(dx, top + dy),
                        atlas.get_pixel(x + dx, y + dy),
                        "{path} at {dx},{dy}"
                    );
                }
            }
        }
        assert_eq!(dynamic, if kind == "items" { 96 } else { 0 });
        println!(
            "PASS {kind} assets={assets} entries={entry_count} atlas={}x{} dynamic={dynamic} placeholders=0",
            atlas.width(),
            atlas.height()
        );
    }
}
