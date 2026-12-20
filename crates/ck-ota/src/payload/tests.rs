use super::*;
use ck_common::{compress_bytes, sha256_bytes, CompressionAlgo, NoopSink};
use wire::encode::{bytes, number};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

const BS: usize = 4096;

fn extent(field: u32, start: u64, count: u64) -> Vec<u8> {
    bytes(field, &[number(1, start), number(2, count)].concat())
}

fn archive(path: &Path, manifest: &[u8], data: &[u8]) -> CkResult<()> {
    let mut f = File::create(path)?;
    f.write_all(b"CrAU")?;
    f.write_all(&2u64.to_be_bytes())?;
    f.write_all(&(manifest.len() as u64).to_be_bytes())?;
    f.write_all(&3u32.to_be_bytes())?;
    f.write_all(manifest)?;
    f.write_all(b"sig")?;
    f.write_all(data)?;
    Ok(())
}

#[test]
fn cancellation_during_extraction_does_not_publish_any_partition() -> CkResult<()> {
    #[derive(Default)]
    struct CancelOnProgress(ck_common::CancelToken);
    impl ProgressSink for CancelOnProgress {
        fn cancel_token(&self) -> &ck_common::CancelToken {
            &self.0
        }
        fn log(&self, _: ck_common::LogLevel, _: &str) {}
        fn progress(&self, _: Option<f32>, _: &str) {
            self.0.cancel();
        }
    }
    let dir = tempfile::tempdir()?;
    let payload = dir.path().join("payload.bin");
    let data = vec![1; 2 * BUFFER];
    let op = replacement(0, 0, &data, extent(6, 0, (data.len() / BS) as u64));
    let manifest = [
        part("first", &data, std::slice::from_ref(&op)),
        part("second", &data, &[op]),
    ]
    .concat();
    archive(&payload, &manifest, &data)?;
    let out = dir.path().join("out");
    let result =
        extract_payload_partitions(&payload, &out, None, true, &CancelOnProgress::default());
    assert!(matches!(result, Err(CkError::Canceled)));
    assert_eq!(fs::read_dir(&out)?.count(), 0);
    Ok(())
}

fn part(name: &str, image: &[u8], ops: &[Vec<u8>]) -> Vec<u8> {
    let meta = [
        number(1, image.len() as u64),
        bytes(2, &sha256_bytes(image)),
    ]
    .concat();
    let mut p = [bytes(1, name.as_bytes()), bytes(7, &meta)].concat();
    for op in ops {
        p.extend(bytes(8, op));
    }
    bytes(13, &p)
}

fn replacement(kind: u64, offset: usize, data: &[u8], dst: Vec<u8>) -> Vec<u8> {
    let hash_id = if kind == 14 { 7 } else { 8 };
    [
        number(1, kind),
        number(2, offset as u64),
        number(3, data.len() as u64),
        dst,
        number(7, BS as u64),
        bytes(hash_id, &sha256_bytes(data)),
    ]
    .concat()
}

fn xz(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut writer = lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1))?;
    writer.write_all(data)?;
    writer.finish()
}

fn extract_xz(blob: &[u8], expected: &[u8]) -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let payload = dir.path().join("payload.bin");
    let op = replacement(8, 0, blob, extent(6, 0, 1));
    archive(&payload, &part("abl", expected, &[op]), blob)?;
    let paths = extract_payload_partitions(&payload, dir.path(), None, true, &NoopSink::new())?;
    assert_eq!(fs::read(&paths[0])?, expected);
    Ok(())
}

#[test]
fn replace_xz_arm_thumb_and_arm64_bcj_concatenated() -> CkResult<()> {
    // Four BL instructions per stream. The uncompressed LZMA2 chunks
    // expose the BCJ-adjusted branch offsets directly in the fixture.
    let mut blob = hex::decode(concat!(
        "fd377a585a000004e6d6b44602010700210110002553fbcf", // ARM
        "01000f020000eb030000eb040000eb050000eb002e780b9a914ab509",
        "00012810e50b6c601fb6f37d010000000004595a",
        "00000000",                                         // Stream Padding
        "fd377a585a000004e6d6b4460201080021011000f0e1ad3e", // Thumb
        "01000f00f002f800f004f800f006f800f008f80024908a4dd79e3179",
        "00012810e50b6c601fb6f37d010000000004595a",
        "fd377a585a000004e6d6b44602010a0021011000fb406573", // ARM64
        "01000f0000009401000094020000940300009400a084b4c8c7a66737",
        "00012810e50b6c601fb6f37d010000000004595a",
    ))
    .expect("XZ fixtures");
    let mut image = vec![0; BS];
    image[..16].copy_from_slice(&[0, 0, 0, 0xeb].repeat(4));
    image[16..32].copy_from_slice(&[0, 0xf0, 0, 0xf8].repeat(4));
    image[32..48].copy_from_slice(&[0, 0, 0, 0x94].repeat(4));
    blob.extend(xz(&image[48..])?);
    blob.extend([0; 8]);
    extract_xz(&blob, &image)
}

#[test]
fn replace_xz_requires_valid_footer_padding_and_exact_length() -> CkResult<()> {
    let data = vec![5; BS];
    let stream = xz(&data)?;
    extract_xz(&[stream.as_slice(), &[0; 4]].concat(), &data)?;
    for tail in [
        vec![0],
        vec![0; 3],
        vec![0, 0, 0, 1],
        b"garbage!".to_vec(),
        xz(b"extra")?,
    ] {
        assert!(extract_xz(&[stream.as_slice(), &tail].concat(), &data).is_err());
    }
    assert!(extract_xz(&stream[..stream.len() - 4], &data).is_err());
    let mut bad = stream;
    let footer = bad.len() - 12;
    bad[footer] ^= 1;
    assert!(extract_xz(&bad, &data).is_err());
    Ok(())
}

fn ota_zip(path: &Path, name: &str, method: CompressionMethod, payload: &[u8]) -> CkResult<()> {
    let mut writer = ZipWriter::new(File::create(path)?);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    writer
        .start_file("META-INF/metadata", stored)
        .expect("metadata");
    writer.write_all(b"ota-type=AB")?;
    if name == "payload.bin" {
        writer
            .start_file("nested/payload.bin", stored)
            .expect("decoy");
        writer.write_all(b"ignored")?;
    }
    writer
        .start_file(name, stored.compression_method(method).large_file(true))
        .expect("payload");
    writer.write_all(payload)?;
    writer.start_file("after", stored).expect("following entry");
    writer.write_all(&[0; BS])?;
    writer.finish().expect("complete ZIP");
    Ok(())
}

#[test]
fn stored_zip_payload_verified_extraction() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let raw = dir.path().join("payload.bin");
    let ota = dir.path().join("ota.zip");
    let boot = vec![0xa5; BS];
    let vendor = vec![0x5a; BS];
    let manifest = [
        part("boot", &boot, &[replacement(0, 0, &boot, extent(6, 0, 1))]),
        part(
            "vendor",
            &vendor,
            &[replacement(0, BS, &vendor, extent(6, 0, 1))],
        ),
    ]
    .concat();
    archive(&raw, &manifest, &[boot.clone(), vendor.clone()].concat())?;
    let payload = fs::read(&raw)?;
    let raw_offset = inspect_payload(&raw)?.data_offset;
    for (i, name) in ["payload.bin", "update/PAYLOAD.BIN"]
        .into_iter()
        .enumerate()
    {
        ota_zip(&ota, name, CompressionMethod::Stored, &payload)?;
        let info = inspect_payload(&ota)?;
        assert_eq!(info.partitions.len(), 2);
        assert!(info.data_offset > raw_offset);
        let out = dir.path().join(format!("out-{i}"));
        let paths = extract_payload_partitions(&ota, &out, None, true, &NoopSink::new())?;
        assert_eq!(paths, [out.join("boot.img"), out.join("vendor.img")]);
        assert_eq!(fs::read(&paths[0])?, boot);
        assert_eq!(fs::read(&paths[1])?, vendor);
    }
    Ok(())
}

#[test]
fn zip_payload_rejects_compression_and_truncation() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let raw = dir.path().join("payload.bin");
    let ota = dir.path().join("ota.zip");
    let data = vec![1; BS];
    let manifest = part("boot", &data, &[replacement(0, 0, &data, extent(6, 0, 1))]);
    archive(&raw, &manifest, &data)?;
    let payload = fs::read(&raw)?;
    ota_zip(&ota, "payload.bin", CompressionMethod::Deflated, &payload)?;
    assert!(matches!(
        inspect_payload(&ota),
        Err(CkError::Unsupported(msg)) if msg == "payload.bin inside ZIP is compressed; extract payload.bin first"
    ));
    for bad in [
        b"nope".as_slice(),
        &payload[..4],
        &payload[..25],
        &payload[..payload.len() - 1],
    ] {
        ota_zip(&ota, "payload.bin", CompressionMethod::Stored, bad)?;
        assert!(inspect_payload(&ota).is_err());
        assert!(
            extract_payload_partitions(&ota, dir.path(), None, false, &NoopSink::new()).is_err()
        );
        assert!(!dir.path().join("boot.img").exists());
    }
    Ok(())
}

#[test]
fn multi_partition_verified_extraction() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let payload = dir.path().join("payload.bin");
    let out = dir.path().join("out");
    let sink = NoopSink::new();
    let mut blobs = Vec::new();
    let mut ops = Vec::new();
    let mut system = vec![0; BS * 6];
    for (kind, start, algo) in [
        (1, 4, CompressionAlgo::Bzip2),
        (8, 0, CompressionAlgo::Xz),
        (14, 2, CompressionAlgo::Zstd),
    ] {
        let raw = vec![kind as u8; BS];
        let data = compress_bytes(algo, &raw, 3)?;
        system[start * BS..(start + 1) * BS].copy_from_slice(&raw);
        ops.push(replacement(
            kind,
            blobs.len(),
            &data,
            extent(6, start as u64, 1),
        ));
        blobs.extend(data);
    }
    ops.push([number(1, 6), extent(6, 1, 1)].concat());
    ops.push([number(1, 7), extent(6, 3, 1)].concat());
    let system_part = part("system", &system, &ops);
    let boot = [vec![3; BS], vec![2; BS], vec![1; BS]].concat();
    let data = [vec![1; BS], vec![3; BS], vec![2; BS]].concat();
    let op = replacement(
        0,
        blobs.len(),
        &data,
        [extent(6, 2, 1), extent(6, 0, 2)].concat(),
    );
    blobs.extend(data);
    let group = [bytes(1, b"main"), number(2, 65536), bytes(3, b"system")].concat();
    let dynamic = [
        bytes(1, &group),
        number(2, 1),
        number(3, 1),
        bytes(4, b"gz"),
        number(5, 3),
        bytes(6, &number(1, 1)),
        number(7, 8192),
    ]
    .concat();
    let manifest = [
        system_part,
        part("boot", &boot, &[op]),
        number(3, 4096),
        number(4, blobs.len() as u64),
        number(5, 2),
        number(12, 9),
        number(14, 123),
        bytes(15, &dynamic),
        number(16, 1),
        bytes(18, b"2026-01-01"),
        number(100, 42),
    ]
    .concat();
    blobs.extend(b"XY");
    archive(&payload, &manifest, &blobs)?;
    let info = inspect_payload(&payload)?;
    assert_eq!(info.version, 2);
    assert_eq!(info.data_offset, 27 + manifest.len() as u64);
    assert_eq!(info.minor_version, 9);
    assert_eq!(info.max_timestamp, 123);
    assert!(info.partial_update);
    assert_eq!(info.security_patch_level.as_deref(), Some("2026-01-01"));
    assert_eq!(info.partitions.len(), 2);
    assert_eq!(info.partitions[0].operation_count, 5);
    assert_eq!(info.partitions[0].size, system.len() as u64);
    let meta = info.dynamic_partition_metadata.expect("dynamic metadata");
    assert!(meta.threaded && meta.snapshot_enabled && meta.vabc_enabled);
    assert_eq!(meta.groups[0].partition_names, ["system"]);
    let paths = extract_payload_partitions(&payload, &out, None, true, &sink)?;
    assert_eq!(paths, [out.join("system.img"), out.join("boot.img")]);
    assert_eq!(fs::read(&paths[0])?, system);
    assert_eq!(fs::read(&paths[1])?, boot);
    let filtered = dir.path().join("filtered");
    let files =
        extract_payload_partitions(&payload, &filtered, Some(&["boot".into()]), true, &sink)?;
    assert_eq!(files, [filtered.join("boot.img")]);
    assert!(!filtered.join("system.img").exists());
    Ok(())
}

#[test]
fn hashes_fail_independently_and_preserve_existing_files() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let payload = dir.path().join("payload.bin");
    let out = dir.path().join("boot.img");
    let sink = NoopSink::new();
    fs::write(&out, b"old")?;
    let good = vec![4; BS];
    let bad = vec![5; BS];
    for (expected_blob, expected_image) in [(&bad, &good), (&good, &bad)] {
        let op = replacement(0, 0, expected_blob, extent(6, 0, 1));
        archive(&payload, &part("boot", expected_image, &[op]), &good)?;
        assert!(matches!(
            extract_payload_partitions(&payload, dir.path(), None, true, &sink),
            Err(CkError::Integrity(_))
        ));
        assert_eq!(fs::read(&out)?, b"old");
    }
    extract_payload_partitions(&payload, dir.path(), None, false, &sink)?;
    assert_eq!(fs::read(out)?, good);
    sink.cancel_token().cancel();
    assert!(matches!(
        extract_payload_partitions(&payload, dir.path(), None, false, &sink),
        Err(CkError::Canceled)
    ));
    Ok(())
}

#[test]
fn source_copy_requires_explicit_old_image() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let payload = dir.path().join("payload.bin");
    let out = dir.path().join("out");
    let sink = NoopSink::new();
    let old = [vec![8; BS], vec![9; BS]].concat();
    fs::write(dir.path().join("vendor.img"), &old)?;
    let new = [vec![9; BS], vec![8; BS]].concat();
    let op = [
        number(1, 4),
        extent(4, 1, 1),
        extent(4, 0, 1),
        extent(6, 0, 2),
        bytes(9, &sha256_bytes(&new)),
    ]
    .concat();
    let p = [
        bytes(1, b"vendor"),
        bytes(6, &number(1, old.len() as u64)),
        bytes(7, &bytes(2, &sha256_bytes(&new))),
        bytes(8, &op),
    ]
    .concat();
    archive(&payload, &bytes(13, &p), &[])?;
    assert!(matches!(
        extract_payload_partitions(&payload, &out, None, true, &sink),
        Err(CkError::Unsupported(_))
    ));
    let files = extract_payload_partitions_with_source(
        &payload,
        &out,
        Some(dir.path()),
        None,
        true,
        &sink,
    )?;
    assert_eq!(fs::read(&files[0])?, new);
    Ok(())
}

#[test]
fn verity_and_fec_are_inspectable_but_require_reconstruction() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("payload.bin");
    let out = dir.path().join("system.img");
    let sink = NoopSink::new();
    for (tree, fec, reason) in [(1, 0, "verity"), (0, 1, "FEC"), (0, 0, "")] {
        let p = [
            bytes(1, b"system"),
            bytes(7, &number(1, (3 * BS) as u64)),
            extent(10, 0, 1),
            extent(11, 1, tree),
            bytes(12, b"sha256"),
            bytes(13, &[0, 255]),
            extent(14, 0, 2),
            extent(15, 2, fec),
            number(16, 3),
        ]
        .concat();
        archive(
            &path,
            &[bytes(13, &p), part("boot", &[], &[])].concat(),
            &[],
        )?;
        let info = inspect_payload(&path)?;
        let parsed = &info.partitions[0];
        assert_eq!(parsed.hash_tree_data_extent.map(|e| e.num_blocks), Some(1));
        assert_eq!(parsed.hash_tree_algorithm.as_deref(), Some("sha256"));
        assert_eq!(parsed.hash_tree_salt, Some(vec![0, 255]));
        assert_eq!(parsed.fec_data_extent.map(|e| e.num_blocks), Some(2));
        assert_eq!(parsed.fec_roots, Some(3));
        fs::write(&out, b"original")?;
        let result = extract_payload_partitions(&path, dir.path(), None, false, &sink);
        if reason.is_empty() {
            result?;
            assert_eq!(fs::read(&out)?, vec![0; 3 * BS]);
        } else {
            assert!(matches!(result, Err(CkError::Unsupported(msg)) if msg.contains(reason)));
            assert_eq!(fs::read(&out)?, b"original");
            extract_payload_partitions(&path, dir.path(), Some(&["boot".into()]), true, &sink)?;
        }
    }
    Ok(())
}

#[test]
fn source_copy_checks_whole_old_image_even_outside_copied_blocks() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let payload = dir.path().join("payload.bin");
    let out = dir.path().join("out");
    let sink = NoopSink::new();
    let old = [vec![1; BS], vec![2; BS], vec![3; BS]].concat();
    let source = dir.path().join("system.img");
    let extract = |verify| {
        extract_payload_partitions_with_source(
            &payload,
            &out,
            Some(dir.path()),
            None,
            verify,
            &sink,
        )
    };
    for info in [number(1, old.len() as u64), bytes(2, &sha256_bytes(&old))] {
        let mut p = [bytes(1, b"system"), bytes(6, &info)].concat();
        for block in 0..2 {
            p.extend(bytes(
                8,
                &[number(1, 4), extent(4, block, 1), extent(6, block, 1)].concat(),
            ));
        }
        archive(&payload, &bytes(13, &p), &[])?;
        fs::write(&source, &old)?;
        let target = extract(true)?.remove(0);
        assert_eq!(fs::read(&target)?, &old[..2 * BS]);
        fs::write(&target, b"original")?;
        let mut bad = old.clone();
        if info == number(1, old.len() as u64) {
            bad.push(0);
        } else {
            bad[2 * BS] ^= 1;
        }
        fs::write(&source, bad)?;
        assert!(matches!(extract(true), Err(CkError::Integrity(_))));
        assert_eq!(fs::read(&target)?, b"original");
        extract(false)?;
        assert_eq!(fs::read(&target)?, &old[..2 * BS]);
    }
    Ok(())
}

#[test]
fn holes_consume_stream_bytes_without_physical_offsets() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let payload = dir.path().join("payload.bin");
    let sink = NoopSink::new();
    let data = [vec![1; BS], vec![2; BS], vec![3; BS], vec![4; BS]].concat();
    let dst = [
        extent(6, u64::MAX, 1),
        extent(6, 1, 1),
        extent(6, u64::MAX, 1),
        extent(6, 0, 1),
    ]
    .concat();
    let op = replacement(0, 0, &data, dst.clone());
    let p = [bytes(1, b"boot"), bytes(8, &op)].concat();
    archive(&payload, &bytes(13, &p), &data)?;
    assert_eq!(
        inspect_payload(&payload)?.partitions[0].size,
        (2 * BS) as u64
    );
    let paths = extract_payload_partitions(&payload, dir.path(), None, true, &sink)?;
    assert_eq!(fs::read(&paths[0])?, [vec![4; BS], vec![2; BS]].concat());
    let truncated = replacement(0, 0, &data[..3 * BS], dst);
    archive(
        &payload,
        &part("boot", &data[..2 * BS], &[truncated]),
        &data[..3 * BS],
    )?;
    assert!(extract_payload_partitions(&payload, dir.path(), None, false, &sink).is_err());
    assert!(Extent {
        start_block: u64::MAX,
        num_blocks: u64::MAX
    }
    .bounds(BS as u32)
    .is_err());

    fs::write(dir.path().join("vendor.img"), &data[..BS])?;
    let expected = [vec![0; BS], vec![1; BS]].concat();
    let op = [
        number(1, 4),
        extent(4, u64::MAX, 1),
        extent(4, 0, 1),
        extent(6, 0, 2),
        bytes(9, &sha256_bytes(&expected)),
    ]
    .concat();
    let p = [
        bytes(1, b"vendor"),
        bytes(6, &number(1, BS as u64)),
        bytes(8, &op),
    ]
    .concat();
    archive(&payload, &bytes(13, &p), &[])?;
    let paths = extract_payload_partitions_with_source(
        &payload,
        &dir.path().join("out"),
        Some(dir.path()),
        None,
        true,
        &sink,
    )?;
    assert_eq!(fs::read(&paths[0])?, expected);
    Ok(())
}

#[test]
fn bounds_paths_and_decoded_lengths() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("payload.bin");
    let data = vec![7; BS];
    let op = replacement(0, 0, &data, extent(6, 0, 1));
    for invalid in [
        part("../evil", &data, std::slice::from_ref(&op)),
        part("boot", &data, &[op.clone(), op.clone()]),
        part("boot", &data, &[replacement(0, 1, &data, extent(6, 0, 1))]),
        part(
            "boot",
            &data,
            &[replacement(0, 0, &data, extent(6, u64::MAX - 1, 2))],
        ),
        part("boot", &data, &[replacement(0, 0, &data, extent(6, 1, 1))]),
        [
            part("boot", &data, std::slice::from_ref(&op)),
            part("BOOT", &data, &[op]),
        ]
        .concat(),
        vec![106, 255],
    ] {
        archive(&file, &invalid, &data)?;
        assert!(inspect_payload(&file).is_err());
    }
    for n in [BS - 1, BS + 1] {
        let compressed = compress_bytes(CompressionAlgo::Zstd, &vec![7; n], 2)?;
        archive(
            &file,
            &part(
                "boot",
                &data,
                &[replacement(14, 0, &compressed, extent(6, 0, 1))],
            ),
            &compressed,
        )?;
        assert!(
            extract_payload_partitions(&file, dir.path(), None, false, &NoopSink::new()).is_err()
        );
    }
    fs::write(
        &file,
        [
            b"CrAU".as_slice(),
            &2u64.to_be_bytes(),
            &u64::MAX.to_be_bytes(),
            &[0; 4],
        ]
        .concat(),
    )?;
    assert!(inspect_payload(&file).is_err());
    Ok(())
}

#[test]
fn properties_preserve_base64_padding() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("payload_properties.txt");
    fs::write(
        &file,
        "\u{feff}# comment\r\nFILE_HASH=abc==\r\nFILE_SIZE=7\n",
    )?;
    assert_eq!(read_payload_properties(&file)?["FILE_HASH"], "abc==");
    Ok(())
}
