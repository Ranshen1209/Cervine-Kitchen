use byteorder::{ByteOrder, LittleEndian as Le};
use ck_common::{sha256_bytes, CancelToken, CkError, CkResult, LogLevel, NoopSink, ProgressSink};
use ck_storage::*;
use std::{fs, path::Path};
use tempfile::tempdir;

const BS: usize = 4096;
const MIB: usize = 1024 * 1024;
const BASE: usize = 3 * BS;

fn random(len: usize) -> Vec<u8> {
    let mut state = 0x38492abcu32;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect()
}
fn mixed() -> Vec<u8> {
    [
        vec![0; BS * 3],
        [0x12, 0x34, 0x56, 0x78].repeat(BS * 3 / 4),
        random(BS * 5),
        vec![0; BS],
    ]
    .concat()
}

#[test]
fn sparse_round_trip_splits_all_runs() -> CkResult<()> {
    let tmp = tempdir()?;
    let src = tmp.path().join("src");
    let dst = tmp.path().join("folder/sparse");
    let raw = tmp.path().join("out");
    let sink = NoopSink::new();
    let bytes = mixed();
    fs::write(&src, &bytes)?;
    assert!(!is_sparse_file(&src)?);
    let info = img2simg(&src, &dst, BS as u32, 2 * BS + 7, &sink)?;
    assert!(is_sparse_file(&dst)?);
    assert_eq!(inspect_sparse(&dst)?, info);
    assert_eq!(
        (info.raw_chunks, info.fill_chunks, info.dont_care_chunks),
        (3, 2, 3)
    );
    assert_eq!(info.header.total_chunks, 8);
    assert_eq!(simg2img(&dst, &raw, &sink)?, bytes.len() as u64);
    assert_eq!(fs::read(&raw)?, bytes);
    fs::write(&src, [])?;
    img2simg(&src, &dst, 4096, BS, &sink)?;
    assert_eq!(simg2img(&dst, &raw, &sink)?, 0);
    assert!(fs::read(raw)?.is_empty());
    Ok(())
}

#[test]
fn sparse_merge_respects_holes_and_numeric_order() -> CkResult<()> {
    let tmp = tempdir()?;
    let src = tmp.path().join("src");
    let first = tmp.path().join("super.img_sparsechunk.2");
    let last = tmp.path().join("super.img_sparsechunk.10");
    let out = tmp.path().join("raw");
    let sink = NoopSink::new();
    for (path, values) in [(&first, [1, 2, 0, 0]), (&last, [0, 3, 4, 0])] {
        fs::write(&src, values.map(|v| vec![v; BS]).concat())?;
        img2simg(&src, path, 4096, 2 * BS, &sink)?;
    }
    let paths = [last, first];
    assert_eq!(merge_sparse_images(&paths, &out, &sink)?, 4 * BS as u64);
    assert_eq!(fs::read(&out)?, [1, 3, 4, 0].map(|v| vec![v; BS]).concat());
    merge_sparse_images_with_sort(&paths, &out, false, &sink)?;
    assert_eq!(fs::read(&out)?, [1, 2, 4, 0].map(|v| vec![v; BS]).concat());
    Ok(())
}

#[test]
fn sparse_crc_header_and_chunk_are_independent_and_atomic() -> CkResult<()> {
    let tmp = tempdir()?;
    let src = tmp.path().join("src");
    let dst = tmp.path().join("sparse");
    let out = tmp.path().join("raw");
    let bytes = mixed();
    fs::write(&src, &bytes)?;
    let sink = NoopSink::new();
    let info = img2simg(&src, &dst, 4096, MIB, &sink)?;
    let mut data = fs::read(&dst)?;
    let crc = crc32fast::hash(&bytes);
    Le::write_u32(&mut data[20..], info.header.total_chunks + 1);
    Le::write_u32(&mut data[24..], crc);
    data.extend_from_slice(&[0xc4, 0xca, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0]);
    data.extend_from_slice(&crc.to_le_bytes());
    fs::write(&dst, &data)?;
    simg2img(&dst, &out, &sink)?;
    assert_eq!(bytes, fs::read(&out)?);
    fs::write(&out, b"existing")?;
    for pos in [24, data.len() - 1] {
        data[pos] ^= 1;
        fs::write(&dst, &data)?;
        assert!(matches!(
            simg2img(&dst, &out, &sink),
            Err(CkError::Integrity(_))
        ));
        assert_eq!(fs::read(&out)?, b"existing");
        data[pos] ^= 1;
    }
    Ok(())
}

#[test]
fn sparse_index_and_merge_verify_header_and_intermediate_crc() -> CkResult<()> {
    let tmp = tempdir()?;
    let sink = NoopSink::new();
    let mut cfg = config(tmp.path(), SuperSlotMode::AOnly, true)?;
    let path = tmp.path().join("input.sparse");
    cfg.partitions = vec![("system".into(), path.clone())];
    let raw = tmp.path().join("input.raw");
    let bytes = mixed();
    fs::write(&raw, &bytes)?;
    let info = img2simg(&raw, &path, BS as u32, MIB, &sink)?;
    let mut data = fs::read(&path)?;
    let header_crc = crc32fast::hash(&bytes);
    // Insert a running CRC after the first two chunks (hole and fill).
    let pos = 28 + 12 + 16;
    let mut chunk = vec![0xc4, 0xca, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0];
    chunk.extend(crc32fast::hash(&bytes[..6 * BS]).to_le_bytes());
    data.splice(pos..pos, chunk);
    Le::write_u32(&mut data[20..], info.header.total_chunks + 1);
    Le::write_u32(&mut data[24..], header_crc);
    fs::write(&path, &data)?;
    assert_eq!(inspect_sparse(&path)?.crc32_chunks, 1);
    let original = pack_super(&cfg, &sink)?;
    for index in [24, pos + 12, pos + 16 + 12] {
        let mut bad = data.clone();
        if index == pos + 12 {
            bad[24..28].fill(0);
        }
        bad[index] ^= 1;
        fs::write(&path, bad)?;
        assert!(matches!(inspect_sparse(&path), Err(CkError::Integrity(_))));
        assert!(matches!(
            pack_super(&cfg, &sink),
            Err(CkError::Integrity(_))
        ));
        assert!(matches!(inspect_super(&path), Err(CkError::Integrity(_))));
        assert!(matches!(
            merge_sparse_images(std::slice::from_ref(&path), &cfg.output_path, &sink),
            Err(CkError::Integrity(_))
        ));
        assert_eq!(inspect_super(&cfg.output_path)?, original);
    }
    let mut header_only = data;
    header_only.drain(pos..pos + 16);
    Le::write_u32(&mut header_only[20..], info.header.total_chunks);
    header_only[24] ^= 1;
    fs::write(&path, header_only)?;
    assert!(matches!(
        pack_super(&cfg, &sink),
        Err(CkError::Integrity(_))
    ));
    Ok(())
}

#[test]
fn sparse_malformed_and_extended_headers() -> CkResult<()> {
    let tmp = tempdir()?;
    let src = tmp.path().join("sparse");
    let out = tmp.path().join("out");
    let sink = NoopSink::new();
    let mut v = vec![0; 52];
    Le::write_u32(&mut v, 0xed26ff3a);
    Le::write_u16(&mut v[4..], 1);
    Le::write_u16(&mut v[8..], 32);
    Le::write_u16(&mut v[10..], 16);
    Le::write_u32(&mut v[12..], 4096);
    Le::write_u32(&mut v[16..], 1);
    Le::write_u32(&mut v[20..], 1);
    Le::write_u16(&mut v[32..], 0xcac2);
    Le::write_u32(&mut v[36..], 1);
    Le::write_u32(&mut v[40..], 20);
    v[48..].copy_from_slice(&[1, 2, 3, 4]);
    fs::write(&src, &v)?;
    simg2img(&src, &out, &sink)?;
    assert_eq!(fs::read(&out)?, [1, 2, 3, 4].repeat(1024));
    for i in [4, 8, 10, 12, 16, 20, 32, 36, 40] {
        let mut bad = v.clone();
        bad[i..i + 4].fill(0xff);
        fs::write(&src, bad)?;
        assert!(inspect_sparse(&src).is_err());
    }
    fs::write(&src, &v[..51])?;
    assert!(simg2img(&src, &out, &sink).is_err());
    assert!(img2simg(&src, &out, 4096, BS, &sink).is_err());
    assert!(img2simg(&src, &out, 0, BS, &sink).is_err());
    Ok(())
}

struct CancelOnProgress(CancelToken);
impl ProgressSink for CancelOnProgress {
    fn log(&self, _: LogLevel, _: &str) {}
    fn progress(&self, pct: Option<f32>, _: &str) {
        assert!(pct.is_some_and(|p| (0.0..=100.0).contains(&p)));
        self.0.cancel();
    }
    fn cancel_token(&self) -> &CancelToken {
        &self.0
    }
}

#[test]
fn midstream_cancellation_preserves_destination() -> CkResult<()> {
    let tmp = tempdir()?;
    let src = tmp.path().join("raw");
    let out = tmp.path().join("sparse");
    fs::write(&src, random(MIB * 2))?;
    fs::write(&out, b"previous")?;
    let sink = CancelOnProgress(CancelToken::new());
    assert!(matches!(
        img2simg(&src, &out, 4096, MIB, &sink),
        Err(CkError::Canceled)
    ));
    assert_eq!(fs::read(&out)?, b"previous");
    img2simg(&src, &out, 4096, MIB, &NoopSink::new())?;
    let sink = CancelOnProgress(CancelToken::new());
    assert!(matches!(
        simg2img(&out, &src, &sink),
        Err(CkError::Canceled)
    ));
    assert_eq!(fs::read(&src)?, random(MIB * 2));
    Ok(())
}

fn config(dir: &Path, mode: SuperSlotMode, sparse: bool) -> CkResult<SuperPackConfig> {
    let system = dir.join("system.img");
    let vendor = dir.join("vendor.img");
    fs::write(&system, mixed())?;
    fs::write(&vendor, [0xa5; BS])?;
    let sparse_vendor = dir.join("vendor.sparse");
    img2simg(&vendor, &sparse_vendor, 4096, MIB, &NoopSink::new())?;
    Ok(SuperPackConfig {
        output_path: dir.join("super.img"),
        partitions: vec![("system".into(), system), ("vendor".into(), sparse_vendor)],
        group_name: "qti_dynamic_partitions".into(),
        super_size_bytes: (4 * MIB) as u64,
        slot_mode: mode,
        sparse,
        ..Default::default()
    })
}

fn verify_binary(data: &[u8], slots: usize, virtual_ab: bool) {
    assert_eq!(data.len(), 4 * MIB);
    assert_eq!(&data[BS..2 * BS], &data[2 * BS..3 * BS]);
    let mut geo = data[BS..BS + 52].to_vec();
    assert_eq!(Le::read_u32(&geo), 0x616c4467);
    assert_eq!(Le::read_u32(&geo[44..]), slots as u32);
    let hash = geo[8..40].to_vec();
    geo[8..40].fill(0);
    assert_eq!(hash, sha256_bytes(&geo));
    for n in 0..2 * slots {
        let base = BASE + n * 65536;
        let slot = &data[base..base + 65536];
        assert_eq!(slot, &data[BASE..BASE + 65536]);
        assert_eq!(Le::read_u32(slot), 0x414c5030);
        let size = Le::read_u32(&slot[8..]) as usize;
        assert_eq!(size, if virtual_ab { 256 } else { 128 });
        if virtual_ab {
            assert_eq!(Le::read_u32(&slot[128..]), 1);
        }
        let mut header = slot[..size].to_vec();
        header[12..44].fill(0);
        assert_eq!(&slot[12..44], sha256_bytes(&header));
        let tables = &slot[size..size + Le::read_u32(&slot[44..]) as usize];
        assert_eq!(&slot[48..80], sha256_bytes(tables));
        let first = Le::read_u32(&slot[92..]) as usize;
        assert_eq!(Le::read_u32(&tables[first + 8..]), 0);
        assert_eq!(Le::read_u64(&tables[first + 12..]), 2048);
        assert_eq!(Le::read_u64(&tables[first + 24 + 12..]), 4096);
    }
}

fn super_round_trip(mode: SuperSlotMode, sparse: bool) -> CkResult<()> {
    let tmp = tempdir()?;
    let dir = tmp.path();
    let cfg = config(dir, mode, sparse)?;
    let sink = NoopSink::new();
    let info = pack_super(&cfg, &sink)?;
    assert_eq!(info, inspect_super(&cfg.output_path)?);
    assert_eq!(info.slot_mode, mode);
    assert_eq!(info.sparse, sparse);
    let ab = mode != SuperSlotMode::AOnly;
    assert_eq!(info.geometry.metadata_slot_count, if ab { 3 } else { 2 });
    assert_eq!(info.partitions.len(), if ab { 4 } else { 2 });
    assert_eq!(info.groups[1].used_bytes, (mixed().len() + BS) as u64);
    let out = dir.join("out");
    let results = unpack_super(&cfg.output_path, &out, None, &sink)?;
    assert_eq!(results.len(), info.partitions.len());
    assert_eq!(fs::read(&results[0])?, mixed());
    assert_eq!(fs::read(&results[1])?, [0xa5; BS]);
    if ab {
        assert_eq!(info.partitions[0].name, "system_a");
        assert_eq!(info.partitions[2].name, "system_b");
        assert!(fs::read(&results[2])?.is_empty());
    }
    let selected = unpack_super(
        &cfg.output_path,
        &out,
        Some(&[info.partitions[1].name.clone()]),
        &sink,
    )?;
    assert_eq!(selected, [results[1].clone()]);
    let raw = dir.join("expanded");
    let file = if sparse {
        simg2img(&cfg.output_path, &raw, &sink)?;
        raw
    } else {
        cfg.output_path
    };
    verify_binary(
        &fs::read(file)?,
        if ab { 3 } else { 2 },
        mode == SuperSlotMode::VirtualAb,
    );
    Ok(())
}

#[test]
fn super_a_only_raw() -> CkResult<()> {
    super_round_trip(SuperSlotMode::AOnly, false)
}
#[test]
fn super_virtual_ab_sparse() -> CkResult<()> {
    super_round_trip(SuperSlotMode::VirtualAb, true)
}
#[test]
fn super_ab_raw() -> CkResult<()> {
    super_round_trip(SuperSlotMode::Ab, false)
}

#[test]
fn physical_ab_reserves_the_larger_slot_and_caps_both_groups() -> CkResult<()> {
    let tmp = tempdir()?;
    let mut cfg = config(tmp.path(), SuperSlotMode::Ab, true)?;
    let sink = NoopSink::new();
    let mib = MIB as u64;
    cfg.super_size_bytes = 0;
    let info = pack_super(&cfg, &sink)?;
    // Both A partitions need aligned starts, B is currently empty.
    assert_eq!(info.block_devices[0].size, 5 * mib);
    assert_eq!(info.groups[1].maximum_size, 2 * mib);
    assert_eq!(info.groups[2].maximum_size, 2 * mib);
    assert_eq!(info.groups[2].used_bytes, 0);
    cfg.partitions.truncate(1);
    let b = tmp.path().join("system_b.img");
    fs::write(&b, vec![5; MIB + BS])?;
    cfg.partitions.push(("system_b".into(), b));
    let info = pack_super(&cfg, &sink)?;
    assert_eq!(info.block_devices[0].size, 5 * mib);
    assert!(info.groups[2].used_bytes > mib);
    cfg.super_size_bytes = 5 * mib - BS as u64;
    assert!(matches!(
        pack_super(&cfg, &sink),
        Err(CkError::InvalidArgument(_))
    ));
    assert_eq!(inspect_super(&cfg.output_path)?, info);
    cfg.super_size_bytes = 6 * mib;
    let info = pack_super(&cfg, &sink)?;
    for group in &info.groups[1..] {
        assert_eq!(group.maximum_size, 2 * mib);
        assert!(group.used_bytes <= group.maximum_size);
    }
    for mode in [SuperSlotMode::VirtualAb, SuperSlotMode::AOnly] {
        cfg.slot_mode = mode;
        let info = pack_super(&cfg, &sink)?;
        for group in &info.groups[1..] {
            assert_eq!(group.maximum_size, 5 * mib);
        }
    }
    Ok(())
}

#[test]
fn super_backup_and_checksum_errors() -> CkResult<()> {
    let tmp = tempdir()?;
    let cfg = config(tmp.path(), SuperSlotMode::AOnly, false)?;
    let expected = pack_super(&cfg, &NoopSink::new())?;
    let data = fs::read(&cfg.output_path)?;
    for (pos, delta) in [
        (BS + 8, BS),
        (BASE + 12, 2 * 65536),
        (BASE + 128, 2 * 65536),
    ] {
        let mut bytes = data.clone();
        bytes[pos] ^= 1;
        fs::write(&cfg.output_path, &bytes)?;
        assert_eq!(inspect_super(&cfg.output_path)?, expected);
        bytes[pos + delta] ^= 1;
        fs::write(&cfg.output_path, &bytes)?;
        assert!(matches!(
            inspect_super(&cfg.output_path),
            Err(CkError::Integrity(_))
        ));
    }
    Ok(())
}

fn resign(slot: &mut [u8]) {
    let header_size = Le::read_u32(&slot[8..]) as usize;
    let len = Le::read_u32(&slot[44..]) as usize;
    let checksum = sha256_bytes(&slot[header_size..header_size + len]);
    slot[48..80].copy_from_slice(&checksum);
    slot[12..44].fill(0);
    let checksum = sha256_bytes(&slot[..header_size]);
    slot[12..44].copy_from_slice(&checksum);
}

#[test]
fn super_linear_then_zero_and_signed_malformed_descriptor() -> CkResult<()> {
    let tmp = tempdir()?;
    let cfg = config(tmp.path(), SuperSlotMode::AOnly, false)?;
    let sink = NoopSink::new();
    pack_super(&cfg, &sink)?;
    let mut bytes = fs::read(&cfg.output_path)?;
    for base in [BASE, BASE + 2 * 65536] {
        let slot = &mut bytes[base..base + 65536];
        Le::write_u16(&mut slot[6..], 1);
        Le::write_u32(&mut slot[128 + 44..], 2);
        Le::write_u32(&mut slot[128 + 52 + 44..], 0);
        let second = 128 + 2 * 52 + 24;
        Le::write_u32(&mut slot[second + 8..], 1);
        Le::write_u64(&mut slot[second + 12..], 0);
        resign(slot);
    }
    fs::write(&cfg.output_path, &bytes)?;
    let paths = unpack_super(
        &cfg.output_path,
        &tmp.path().join("out"),
        Some(&["system".into()]),
        &sink,
    )?;
    assert_eq!(fs::read(&paths[0])?, [mixed(), vec![0; BS]].concat());
    for base in [BASE, BASE + 2 * 65536] {
        let slot = &mut bytes[base..base + 65536];
        Le::write_u32(&mut slot[96..], u32::MAX);
        resign(slot);
    }
    fs::write(&cfg.output_path, &bytes)?;
    assert!(inspect_super(&cfg.output_path).is_err());
    Ok(())
}

#[test]
fn super_sparse_large_capacity_padding_and_explicit_slots() -> CkResult<()> {
    let tmp = tempdir()?;
    let mut cfg = config(tmp.path(), SuperSlotMode::Ab, true)?;
    let sink = NoopSink::new();
    let b = tmp.path().join("b");
    fs::write(&b, b"other slot")?;
    cfg.partitions.push(("system_b".into(), b));
    cfg.super_size_bytes = 1 << 40;
    let info = pack_super(&cfg, &sink)?;
    assert_eq!(info.block_devices[0].size, 1 << 40);
    assert_eq!(info.partitions.len(), 4);
    assert!(fs::metadata(&cfg.output_path)?.len() < MIB as u64);
    let paths = unpack_super(
        &cfg.output_path,
        &tmp.path().join("out"),
        Some(&["system_b".into()]),
        &sink,
    )?;
    let mut expected = b"other slot".to_vec();
    expected.resize(BS, 0);
    assert_eq!(fs::read(&paths[0])?, expected);
    cfg.super_size_bytes = MIB as u64;
    assert!(pack_super(&cfg, &sink).is_err());
    assert_eq!(inspect_super(&cfg.output_path)?, info);
    Ok(())
}

#[test]
fn op_list_all_commands() -> CkResult<()> {
    let text="remove_all_groups\nadd_group dyn 123\nresize_group dyn 1000\nadd system dyn\nresize system 100\nmove system default\nremove system\nremove_group dyn\n";
    let ops = parse_dynamic_partitions_op_list(&format!("\u{feff} # comment\r\n\n{text}# done"))?;
    let generated = generate_dynamic_partitions_op_list(&ops)?;
    assert_eq!(text, generated);
    assert_eq!(parse_dynamic_partitions_op_list(&generated)?, ops);
    for bad in [
        "foo",
        "add ../system g",
        "resize x -1",
        "add_group g 18446744073709551616",
        "remove x y",
    ] {
        assert!(parse_dynamic_partitions_op_list(bad).is_err());
    }
    Ok(())
}

#[test]
fn op_list_generator_validates_every_name() {
    use DynamicPartitionOp::*;
    for bad in [
        "",
        "a\nremove_all_groups",
        "bad#group",
        "bad name",
        "../etc",
        &"x".repeat(37),
    ] {
        for op in [
            AddGroup {
                name: bad.into(),
                size: 1,
            },
            ResizeGroup {
                name: bad.into(),
                size: 1,
            },
            RemoveGroup { name: bad.into() },
            Add {
                name: bad.into(),
                group: "g".into(),
            },
            Add {
                name: "p".into(),
                group: bad.into(),
            },
            Move {
                name: bad.into(),
                group: "g".into(),
            },
            Move {
                name: "p".into(),
                group: bad.into(),
            },
            Resize {
                name: bad.into(),
                size: 1,
            },
            Remove { name: bad.into() },
        ] {
            assert!(generate_dynamic_partitions_op_list(&[RemoveAllGroups, op]).is_err());
        }
    }
}

fn disk(sector: usize, name: &str) -> Vec<u8> {
    let mut disk = vec![0; 64 * sector];
    let entries = &mut disk[2 * sector..2 * sector + 512];
    for (i, start, name) in [(0, 8u64, name), (2, 15, "引导")] {
        let e = &mut entries[i * 128..i * 128 + 128];
        e[..16].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
        e[16] = i as u8 + 1;
        Le::write_u64(&mut e[32..], start);
        Le::write_u64(&mut e[40..], start + 1);
        for (i, c) in name.encode_utf16().enumerate() {
            Le::write_u16(&mut e[56 + 2 * i..], c);
        }
    }
    let crc = crc32fast::hash(entries);
    let h = &mut disk[sector..sector + 92];
    h[..8].copy_from_slice(b"EFI PART");
    Le::write_u32(&mut h[8..], 0x10000);
    Le::write_u32(&mut h[12..], 92);
    Le::write_u64(&mut h[24..], 1);
    Le::write_u64(&mut h[32..], 63);
    Le::write_u64(&mut h[40..], 3);
    Le::write_u64(&mut h[48..], 60);
    h[56] = 10;
    Le::write_u64(&mut h[72..], 2);
    Le::write_u32(&mut h[80..], 4);
    Le::write_u32(&mut h[84..], 128);
    Le::write_u32(&mut h[88..], crc);
    let crc = crc32fast::hash(h);
    Le::write_u32(&mut h[16..], crc);
    disk[8 * sector..10 * sector].copy_from_slice(&random(2 * sector));
    disk[15 * sector..17 * sector].fill(0x3c);
    disk
}

#[test]
fn gpt_512_and_4k_inspect_extract_and_filter() -> CkResult<()> {
    let tmp = tempdir()?;
    let src = tmp.path().join("disk");
    let dir = tmp.path().join("out");
    let sink = NoopSink::new();
    for sector in [512, 4096] {
        fs::write(&src, disk(sector, "boot"))?;
        let info = inspect_gpt(&src)?;
        assert_eq!(info.sector_size as usize, sector);
        assert_eq!(info.partitions.len(), 2);
        assert_eq!(
            info.partitions[0].type_guid,
            "04030201-0605-0807-090a-0b0c0d0e0f10"
        );
        assert_eq!(info.partitions[1].index, 3);
        assert_eq!(info.partitions[1].name, "引导");
        let files = extract_gpt_partitions(&src, &dir, None, &sink)?;
        assert_eq!(fs::read(&files[0])?, random(2 * sector));
        assert_eq!(fs::read(&files[1])?, vec![0x3c; 2 * sector]);
        let selected = extract_gpt_partitions(&src, &dir, Some(&["引导".into()]), &sink)?;
        assert_eq!(selected, [files[1].clone()]);
    }
    Ok(())
}

fn update_gpt_crc(header: &mut [u8], entries: &[u8]) {
    Le::write_u32(&mut header[88..], crc32fast::hash(entries));
    header[16..20].fill(0);
    let crc = crc32fast::hash(&header[..92]);
    Le::write_u32(&mut header[16..], crc);
}

fn factory_disk(sector: usize, first: u64, last: u64) -> Vec<u8> {
    let mut image = disk(sector, "super");
    let (prefix, rest) = image.split_at_mut(2 * sector);
    let entries = &mut rest[..512];
    let userdata = &mut entries[384..];
    userdata[0] = 1;
    userdata[16] = 4;
    Le::write_u64(&mut userdata[32..], first);
    Le::write_u64(&mut userdata[40..], last);
    for (i, c) in "userdata".encode_utf16().enumerate() {
        Le::write_u16(&mut userdata[56 + 2 * i..], c);
    }
    update_gpt_crc(&mut prefix[sector..], entries);
    image
}

#[test]
fn gpt_factory_growable_partition_and_invalid_ranges() -> CkResult<()> {
    let tmp = tempdir()?;
    let src = tmp.path().join("gpt_main0.bin");
    let out = tmp.path().join("out");
    let sink = NoopSink::new();
    fs::write(&src, factory_disk(BS, 61, 60))?;
    let info = inspect_gpt(&src)?;
    let p = &info.partitions[2];
    assert_eq!(p.name, "userdata");
    assert_eq!((p.first_lba, p.last_lba, p.size_bytes), (61, 60, 0));
    assert!(matches!(
        extract_gpt_partitions(&src, &out, Some(&["userdata".into()]), &sink),
        Err(CkError::Unsupported(_))
    ));
    assert!(!out.exists());
    assert_eq!(extract_gpt_partitions(&src, &out, None, &sink)?.len(), 2);
    assert!(!out.join("userdata.img").exists());
    for (first, last) in [(60, 59), (62, 60), (61, 61), (2, 5), (9, 10), (14, 16)] {
        fs::write(&src, factory_disk(BS, first, last))?;
        assert!(matches!(
            inspect_gpt(&src),
            Err(CkError::InvalidFormat { .. })
        ));
    }
    Ok(())
}

#[test]
fn gpt_backup_on_disk_and_standalone_with_padding() -> CkResult<()> {
    let tmp = tempdir()?;
    let src = tmp.path().join("gpt_backup0.bin");
    let out = tmp.path().join("out");
    for sector in [512, 4096] {
        let mut image = factory_disk(sector, 61, 60);
        fs::write(&src, &image)?;
        let primary = inspect_gpt(&src)?;
        image.copy_within(sector..2 * sector, 63 * sector);
        image.copy_within(2 * sector..3 * sector, 61 * sector);
        image[sector..2 * sector].fill(0);
        let (disk, header) = image.split_at_mut(63 * sector);
        Le::write_u64(&mut header[24..], 63);
        Le::write_u64(&mut header[32..], 1);
        Le::write_u64(&mut header[72..], 61);
        update_gpt_crc(header, &disk[61 * sector..61 * sector + 512]);
        fs::write(&src, &image)?;
        let backup = inspect_gpt(&src)?;
        assert_eq!(backup.header.current_lba, 63);
        assert_eq!(backup.partitions, primary.partitions);
        let files = extract_gpt_partitions(&src, &out, None, &NoopSink::new())?;
        assert_eq!(fs::read(&files[0])?, random(2 * sector));

        let mut dump = image[61 * sector..].to_vec();
        fs::write(&src, &dump)?;
        assert_eq!(inspect_gpt(&src)?, backup);
        assert!(extract_gpt_partitions(&src, &out, None, &NoopSink::new()).is_err());
        // A compact dump omits the reserved sector between entries and header.
        dump.drain(sector..2 * sector);
        fs::write(&src, &dump)?;
        assert_eq!(inspect_gpt(&src)?, backup);
        for pos in [32, sector + 56] {
            dump[pos] ^= 1;
            fs::write(&src, &dump)?;
            assert!(matches!(inspect_gpt(&src), Err(CkError::Integrity(_))));
            dump[pos] ^= 1;
        }
    }
    Ok(())
}

#[test]
fn gpt_corruption_truncation_and_unsafe_names() -> CkResult<()> {
    let tmp = tempdir()?;
    let src = tmp.path().join("disk");
    let dir = tmp.path().join("out");
    let sink = NoopSink::new();
    for pos in [512 + 56, 1024 + 70] {
        let mut bytes = disk(512, "boot");
        bytes[pos] ^= 1;
        fs::write(&src, bytes)?;
        assert!(matches!(inspect_gpt(&src), Err(CkError::Integrity(_))));
    }
    fs::write(&src, &disk(512, "boot")[..3 * 512])?;
    assert!(inspect_gpt(&src).is_ok());
    assert!(extract_gpt_partitions(&src, &dir, None, &sink).is_err());
    for name in ["..\\escape", "../escape", "CON", "file:ads", "引导"] {
        fs::write(&src, disk(512, name))?;
        assert!(matches!(
            extract_gpt_partitions(&src, &dir, None, &sink),
            Err(CkError::InvalidPath(_))
        ));
    }
    assert!(!dir.exists());
    Ok(())
}
