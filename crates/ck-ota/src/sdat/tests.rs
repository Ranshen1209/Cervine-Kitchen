use super::*;
use byteorder::{LittleEndian as Le, WriteBytesExt};
use ck_common::NoopSink;

fn raw() -> Vec<u8> {
    [
        vec![0; 4096],
        vec![1; 8192],
        vec![0; 4096],
        vec![2; 4096],
        vec![0; 8192],
    ]
    .concat()
}

#[test]
fn all_versions_raw_and_brotli() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("test.img");
    let out = dir.path().join("out.img");
    fs::write(&src, raw())?;
    let sink = NoopSink::new();
    for version in 1..=4 {
        let files = img2sdat(&src, dir.path(), "system", version, &sink)?;
        assert_eq!(fs::metadata(&files.new_dat)?.len(), 3 * BLOCK);
        assert_eq!(fs::metadata(&files.patch_dat)?.len(), 0);
        let text = fs::read_to_string(&files.transfer_list)?;
        assert!(text.contains("new 4,1,3,4,5\nzero 6,0,1,3,4,5,7"));
        let list = parse_transfer_list(&text)?;
        assert_eq!((list.version, list.total_blocks), (version, 7));
        assert_eq!(
            sdat2img(&files.transfer_list, &files.new_dat, &out, &sink)?,
            version
        );
        assert_eq!(fs::read(&out)?, raw());
        let br = img_to_sdat_br(&src, dir.path(), "vendor", version, 5, &sink)?;
        assert!(br.new_dat.ends_with("vendor.new.dat.br"));
        assert_eq!(
            sdat_br_to_img(&br.transfer_list, &br.new_dat, &out, &sink)?,
            version
        );
        assert_eq!(fs::read(&out)?, raw());
    }
    Ok(())
}

#[test]
fn zero_commands_split_by_block_count() -> CkResult<()> {
    let set = RangeSet::from_ranges([(0, 500), (600, 2200)])?;
    let mut lines = Vec::new();
    command_lines(&mut lines, "zero", &set, &NoopSink::new())?;
    assert_eq!(
        lines,
        b"zero 4,0,500,600,1124\nzero 2,1124,2148\nzero 2,2148,2200\n"
    );
    Ok(())
}

#[test]
fn new_commands_split_large_contiguous_and_fragmented_runs() -> CkResult<()> {
    let set = RangeSet::from_ranges([(0, 500), (600, 1_049_200)])?;
    let mut lines = Vec::new();
    command_lines(&mut lines, "new", &set, &NoopSink::new())?;
    let text = String::from_utf8(lines).expect("ASCII commands");
    assert!(text.starts_with("new 4,0,500,600,1124\nnew 2,1124,2148\n"));
    let list = parse_transfer_list(&format!("1\n{}\n{text}", set.total_blocks()))?;
    let mut count = 0;
    for cmd in list.commands {
        let TransferCommand::New(ranges) = cmd else {
            panic!("expected new")
        };
        assert!(ranges.total_blocks() <= 1024);
        count += ranges.total_blocks();
    }
    assert_eq!(count, set.total_blocks());
    Ok(())
}

#[test]
fn total_blocks_includes_zero_excludes_erase_and_rejects_truncation() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let list = dir.path().join("transfer.list");
    let data = dir.path().join("new.dat");
    let out = dir.path().join("out.img");
    let sink = NoopSink::new();
    fs::write(&data, [7; 4096])?;
    fs::write(&out, b"original")?;
    for bad in [
        "1\n3\nnew 2,0,1\nerase 2,1,3\n",
        "1\n1\nnew 2,0,1\nzero 2,3,5\n",
        "4\n3\n0\n0\n",
    ] {
        fs::write(&list, bad)?;
        assert!(
            matches!(sdat2img(&list, &data, &out, &sink), Err(CkError::InvalidFormat {detail, ..}) if detail.contains("total_blocks"))
        );
        assert_eq!(fs::read(&out)?, b"original");
    }
    fs::write(&list, "1\n3\nnew 2,0,1\nerase 2,1,3\nzero 2,3,5\n")?;
    sdat2img(&list, &data, &out, &sink)?;
    assert_eq!(fs::metadata(out)?.len(), 5 * BLOCK);
    Ok(())
}

#[test]
fn brotli_rejects_truncation_buffered_and_unread_trailing_bytes() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("src.img");
    let out = dir.path().join("out.img");
    let sink = NoopSink::new();
    fs::write(&out, b"original")?;
    for image in [vec![], raw()] {
        fs::write(&src, image)?;
        let files = img_to_sdat_br(&src, dir.path(), "system", 4, 4, &sink)?;
        let valid = fs::read(&files.new_dat)?;
        for bad in [
            valid[..valid.len() - 1].to_vec(),
            [&valid[..], b"garbage"].concat(),
            valid.repeat(2),
        ] {
            fs::write(&files.new_dat, bad)?;
            assert!(sdat_br_to_img(&files.transfer_list, &files.new_dat, &out, &sink).is_err());
            assert_eq!(fs::read(&out)?, b"original");
        }
        let first = numbered(&files.new_dat, 0);
        fs::write(&first, valid)?;
        fs::write(numbered(&files.new_dat, 1), b"extra")?;
        assert!(sdat_br_to_img(&files.transfer_list, &first, &out, &sink).is_err());
        assert_eq!(fs::read(&out)?, b"original");
    }
    Ok(())
}

#[test]
fn multipart_across_block_boundaries_and_explicit_clearing() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let base = dir.path().join("a.new.dat");
    let out = dir.path().join("a.img");
    let list = dir.path().join("a.transfer.list");
    let input = [vec![1; 4096], vec![2; 4096], vec![3; 4096]].concat();
    fs::write(
        &list,
        "4\n4\n0\n0\nnew 4,1,3,4,5\nzero 2,2,3\nerase 4,4,5,8,10\n",
    )?;
    fs::write(numbered(&base, 0), &input[..111])?;
    fs::write(numbered(&base, 1), &input[111..8000])?;
    fs::write(numbered(&base, 2), &input[8000..])?;
    let mut expected = vec![0; 40960];
    expected[4096..8192].fill(1);
    for path in [base.clone(), numbered(&base, 0)] {
        sdat2img(&list, &path, &out, &NoopSink::new())?;
        assert_eq!(fs::read(&out)?, expected);
    }
    fs::write(numbered(&base, 2), b"")?;
    assert!(sdat2img(&list, &base, &out, &NoopSink::new()).is_err());
    assert_eq!(fs::read(&out)?, expected);
    Ok(())
}

fn sparse_sample() -> CkResult<Vec<u8>> {
    let mut data = vec![];
    data.write_u32::<Le>(0xed26ff3a)?;
    for n in [1, 0, 28, 12] {
        data.write_u16::<Le>(n)?;
    }
    for n in [2048, 10, 7, 0x725d_758a] {
        data.write_u32::<Le>(n)?;
    }
    for (kind, count, body) in [
        (0xcac1, 1, vec![7; 2048]),
        (0xcac4, 0, 0x8bf5_1eb9u32.to_le_bytes().to_vec()),
        (0xcac2, 1, vec![1, 2, 3, 4]),
        (0xcac2, 2, vec![0; 4]),
        (0xcac2, 2, vec![9; 4]),
        (0xcac3, 4, vec![]),
        (0xcac4, 0, 0x725d_758au32.to_le_bytes().to_vec()),
    ] {
        data.write_u16::<Le>(kind)?;
        data.write_u16::<Le>(0)?;
        data.write_u32::<Le>(count)?;
        data.write_u32::<Le>(12 + body.len() as u32)?;
        data.extend(body);
    }
    Ok(data)
}

#[test]
fn corrupt_sparse_crc_rejected_before_publishing() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("sparse.img");
    let sink = NoopSink::new();
    let sample = sparse_sample()?;
    for pos in [24, 28 + 12 + 2048 + 12, sample.len() - 1, 40] {
        let mut bad = sample.clone();
        if pos != 24 {
            bad[24..28].fill(0);
        }
        bad[pos] ^= 1;
        fs::write(&src, bad)?;
        assert!(matches!(
            img2sdat(&src, dir.path(), "test", 4, &sink),
            Err(CkError::Integrity(_))
        ));
        assert!(!dir.path().join("test.new.dat").exists());
    }
    Ok(())
}

#[test]
fn sparse_header_crc_excludes_ota_padding() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("sparse.img");
    let sink = NoopSink::new();
    let mut data = sparse_sample()?;
    // Keep only the first 2048-byte RAW chunk, with no CRC chunks.
    data.truncate(28 + 12 + 2048);
    data[16..20].copy_from_slice(&1u32.to_le_bytes());
    data[20..24].copy_from_slice(&1u32.to_le_bytes());
    data[24..28].copy_from_slice(&0x8bf5_1eb9u32.to_le_bytes());
    fs::write(&src, &data)?;
    let files = img2sdat(&src, dir.path(), "test", 4, &sink)?;
    let padded = [vec![7; 2048], vec![0; 2048]].concat();
    assert_eq!(fs::read(&files.new_dat)?, padded);
    data[24] ^= 1;
    fs::write(&src, data)?;
    assert!(matches!(
        img2sdat(&src, dir.path(), "test", 4, &sink),
        Err(CkError::Integrity(_))
    ));
    assert_eq!(fs::read(files.new_dat)?, padded);
    Ok(())
}

#[test]
fn sparse_expansion_and_erase_commands() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("sparse.img");
    let out = dir.path().join("out.img");
    let mut data = sparse_sample()?;
    fs::write(&src, &data)?;
    let sink = NoopSink::new();
    let f = img2sdat(&src, dir.path(), "test", 4, &sink)?;
    assert_eq!(
        fs::read_to_string(&f.transfer_list)?,
        "4\n3\n0\n0\nerase 2,3,5\nnew 4,0,1,2,3\nzero 2,1,2\n"
    );
    sdat2img(&f.transfer_list, &f.new_dat, &out, &sink)?;
    assert_eq!(
        fs::read(&out)?,
        [
            vec![7; 2048],
            [1, 2, 3, 4].repeat(512),
            vec![0; 4096],
            vec![9; 4096],
            vec![0; 8192]
        ]
        .concat()
    );
    data.pop();
    fs::write(&src, &data)?;
    assert!(img2sdat(&src, dir.path(), "test", 4, &sink).is_err());
    Ok(())
}

#[test]
fn transfer_list_versions_and_delta_grammar() -> CkResult<()> {
    use TransferCommand::*;
    let v1 = parse_transfer_list("1\n2\nmove 2,0,1 2,2,3\nbsdiff 0 4 2,2,3 2,1,2")?;
    assert!(matches!(&v1.commands[0],Move(t) if t.source.to_str_spec()=="2,0,1"));
    assert!(matches!(&v1.commands[1],Bsdiff(p) if p.length==4));
    let v2 = parse_transfer_list("2\n2\n1\n1\nstash 0 2,3,4\nmove 2,8,10 2 2,0,1 2,1,2 0:2,0,1")?;
    assert_eq!(v2.stash_entries, 1);
    assert!(matches!(&v2.commands[1],Move(t) if t.stashes.len()==1));
    for ver in [3, 4] {
        let v = parse_transfer_list(&format!("{ver}\r\n2\r\n0\r\n1\r\nstash abc 2,0,1\nmove abc 2,2,3 1 - abc:2,0,1\nfree abc\nimgdiff 0 1024 old new 2,4,5 1 2,8,9"))?;
        assert!(matches!(&v.commands[0],Stash {id,..} if id=="abc"));
        assert!(matches!(&v.commands[2],Free(id) if id=="abc"));
        assert!(
            matches!(&v.commands[3],Imgdiff(p) if p.transfer.source_hash.as_deref()==Some("old"))
        );
    }
    for bad in [
        "5\n0",
        "4\n0\n0",
        "1\n0\nwat",
        "1\n2\nnew 4,2,3,0,1",
        "1\n2\nnew 2,0,1 5",
        "1\n0\nbsdiff 18446744073709551615 1 2,1,2 2,0,1",
        "2\n0\n1\n1\nmove 2,0,2 2 - a:2,1,2",
    ] {
        assert!(parse_transfer_list(bad).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn empty_zero_tail_errors_and_cancellation() -> CkResult<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("input");
    let out = dir.path().join("out");
    let sink = NoopSink::new();
    for mut input in [vec![], vec![0; 8192], vec![6; 4097]] {
        fs::write(&src, &input)?;
        let files = img_to_sdat_br(&src, dir.path(), "boot", 4, 3, &sink)?;
        sdat_br_to_img(&files.transfer_list, &files.new_dat, &out, &sink)?;
        input.resize(input.len().div_ceil(4096) * 4096, 0);
        assert_eq!(fs::read(&out)?, input);
    }
    assert!(img2sdat(&src, dir.path(), "../bad", 4, &sink).is_err());
    let list = dir.path().join("list");
    for text in [
        "1\n0\nerase 2,0,18446744073709551615",
        "1\n1\nmove 2,0,1 2,1,2",
        "1\n1\nnew 2,0,1",
    ] {
        fs::write(&list, text)?;
        assert!(sdat2img(&list, &src, &out, &sink).is_err());
    }
    sink.cancel_token().cancel();
    assert!(matches!(
        img2sdat(&src, dir.path(), "system", 4, &sink),
        Err(CkError::Canceled)
    ));
    Ok(())
}
