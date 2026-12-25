use super::*;
use std::f64::consts::PI;

/// A sine tone at `amp` of full scale.
fn tone(seconds: f64, freq_hz: f64, amp: f64) -> Vec<i16> {
    let n = (spool::SPOOL_RATE as f64 * seconds) as usize;
    (0..n)
        .map(|i| {
            let t = i as f64 / spool::SPOOL_RATE as f64;
            (amp * i16::MAX as f64 * (2.0 * PI * freq_hz * t).sin()) as i16
        })
        .collect()
}

fn rms(samples: &[i16]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples
        .iter()
        .map(|&s| (s as f64) * (s as f64))
        .sum::<f64>()
        / samples.len() as f64)
        .sqrt()
}

/// RMS relative to full scale, in dBFS.
fn dbfs(x: f64) -> f64 {
    if x <= 1e-9 {
        -180.0
    } else {
        20.0 * (x / i16::MAX as f64).log10()
    }
}

fn tmp_path_for(out: &Path) -> PathBuf {
    let mut name = out.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    out.with_file_name(name)
}

fn write_spool(path: &Path, samples: &[i16]) {
    let mut w = spool::SpoolWriter::create(path).expect("create spool");
    w.append(samples).expect("append");
    w.close().expect("close");
}

fn meeting_dir_with(dir: &Path, me_samples: &[i16], them_samples: &[i16]) -> (PathBuf, PathBuf) {
    let me = dir.join(spool::ME_FILE);
    let them = dir.join(spool::THEM_FILE);
    write_spool(&me, me_samples);
    write_spool(&them, them_samples);
    (me, them)
}

#[test]
fn encrypted_archive_write_reports_the_file_error_and_keeps_the_spool() {
    let dir = tempfile::tempdir().unwrap();
    let key = hark_crypto::MasterKey::generate()
        .unwrap()
        .audio_key(1)
        .unwrap();
    let me = dir.path().join(spool::ME_FILE);
    write_spool(&me, &tone(0.2, 440.0, 0.5));
    let before = std::fs::read(&me).unwrap();
    // A directory blocks creation even when the test process is privileged.
    std::fs::create_dir(dir.path().join(format!("{ARCHIVE_FILE}.tmp"))).unwrap();
    let err = compress_meeting_dir_with_key(dir.path(), Some(&key)).unwrap_err();
    assert!(
        matches!(&err, EncodeError::Io(e) if e.raw_os_error().is_some()),
        "{err}"
    );
    assert_eq!(std::fs::read(&me).unwrap(), before);
    assert!(!dir.path().join(ARCHIVE_FILE).exists());
}

#[test]
fn legacy_migration_reports_the_file_error_and_keeps_the_original() {
    let dir = tempfile::tempdir().unwrap();
    let key = hark_crypto::MasterKey::generate()
        .unwrap()
        .audio_key(1)
        .unwrap();
    let me = dir.path().join(spool::ME_FILE);
    write_spool(&me, &[1, 2, 3]);
    let before = std::fs::read(&me).unwrap();
    std::fs::create_dir(dir.path().join(format!("{}.enc.tmp", spool::ME_FILE))).unwrap();
    let err = migrate_meeting_dir(dir.path(), &key).unwrap_err();
    assert!(
        matches!(&err, EncodeError::Io(e) if e.raw_os_error().is_some()),
        "{err}"
    );
    assert_eq!(std::fs::read(&me).unwrap(), before);
}

#[test]
fn archive_keeps_channels_independent_not_joint_stereo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let loud = tone(1.0, 440.0, 0.5);
    let quiet = vec![0i16; loud.len()];
    meeting_dir_with(dir.path(), &loud, &quiet);

    let outcome = compress_meeting_dir(dir.path()).expect("compress");
    assert!(matches!(outcome, CompressOutcome::Compressed { .. }));

    let archive = ArchiveDecoder::open(&dir.path().join(ARCHIVE_FILE)).expect("open archive");
    let (l, r) = archive.decode_all().expect("decode");
    assert!(
        dbfs(rms(&l)) > -20.0,
        "the loud (me) side must survive: {} dBFS",
        dbfs(rms(&l))
    );
    assert!(
        r == quiet,
        "STEREO must preserve every silent sample at digital zero"
    );
}

#[test]
fn fresh_archives_and_mono_exports_preserve_exact_frame_counts() {
    for frames in [
        1, 159, 160, 575, 576, 577, 1152, 4095, 4096, 4097, 16_000, 32_137,
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let samples: Vec<_> = (0..frames)
            .map(|i| (10_000.0 * (2.0 * PI * 400.0 * i as f64 / 16_000.0).sin()) as i16)
            .collect();
        let (me, them) = meeting_dir_with(dir.path(), &samples, &samples[..frames / 2]);
        let mono = dir.path().join("mono.mp3");
        export_mono_mp3(&MeetingAudio::Spools { me, them }, &mono).expect("mono export");
        compress_meeting_dir(dir.path()).expect("compress");
        for path in [mono, dir.path().join(ARCHIVE_FILE)] {
            let (left, right) = ArchiveDecoder::open(&path)
                .expect("open")
                .decode_all()
                .expect("decode");
            assert_eq!(left.len(), frames, "frame count {frames}");
            assert_eq!(right.len(), frames, "right frame count {frames}");
        }
    }
}

#[test]
fn finalization_rejects_an_export_without_gapless_metadata() {
    let mut encoder = lame_builder(1, Mode::Mono, Bitrate::Kbps32).unwrap();
    let samples = tone(1.0, 440.0, 0.4);
    let mut bytes = Vec::with_capacity(mp3lame_encoder::max_required_buffer_size(samples.len()));
    encoder
        .encode_to_vec(MonoPcm(&samples), &mut bytes)
        .unwrap();
    assert!(matches!(
        finish_lame(&mut encoder, &mut bytes),
        Err(EncodeError::Lame(_))
    ));
}

#[test]
fn archive_preserves_audio_in_the_final_fifty_milliseconds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut samples = vec![0; 32_137 - 800];
    samples.extend(tone(0.05, 440.0, 0.4));
    meeting_dir_with(dir.path(), &samples, &vec![0; samples.len()]);
    compress_meeting_dir(dir.path()).expect("compress");
    let (left, right) = ArchiveDecoder::open(&dir.path().join(ARCHIVE_FILE))
        .expect("open archive")
        .decode_all()
        .expect("decode");
    assert_eq!(left.len(), samples.len());
    assert!(
        rms(&left[left.len() - 400..]) > 1000.0,
        "final audio must survive"
    );
    assert!(rms(&right) < 1.0, "silent channel must remain independent");
}

#[test]
fn wavs_are_deleted_after_successful_compression() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (me, them) = meeting_dir_with(dir.path(), &tone(1.0, 440.0, 0.4), &tone(1.0, 550.0, 0.4));

    let outcome = compress_meeting_dir(dir.path()).expect("compress");
    let CompressOutcome::Compressed {
        archive_bytes,
        wav_bytes_freed,
    } = outcome
    else {
        panic!("expected Compressed, got {outcome:?}");
    };
    assert!(archive_bytes > 0);
    assert!(wav_bytes_freed > 0);
    assert!(!me.exists(), "me.wav must be deleted");
    assert!(!them.exists(), "them.wav must be deleted");
    assert!(dir.path().join(ARCHIVE_FILE).exists());
}

#[test]
fn compress_with_no_spools_is_a_no_op() {
    let dir = tempfile::tempdir().expect("tempdir");
    let outcome = compress_meeting_dir(dir.path()).expect("compress");
    assert_eq!(outcome, CompressOutcome::NothingToDo);
}

#[test]
fn truncated_mp3_fails_verify() {
    let dir = tempfile::tempdir().expect("tempdir");
    // 3 s so cutting it down to a handful of bytes leaves a decoded
    // duration far outside the 1 s tolerance, not just a little short.
    let me_samples = tone(3.0, 440.0, 0.4);
    let them_samples = tone(3.0, 550.0, 0.4);
    let (me, them) = meeting_dir_with(dir.path(), &me_samples, &them_samples);
    let expected = stereo::spool_pair_frames(&me, &them).expect("frames");

    let archive = dir.path().join(ARCHIVE_FILE);
    encode_stereo_archive(&me, &them, &archive, None).expect("encode");
    let full = std::fs::read(&archive).expect("read");
    std::fs::write(&archive, &full[..300]).expect("truncate");

    assert!(verify_mp3(&archive, expected).is_err());
}

#[test]
fn recover_removes_an_interrupted_tmp_and_keeps_the_wavs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (me, them) = meeting_dir_with(dir.path(), &tone(1.0, 440.0, 0.3), &tone(1.0, 440.0, 0.3));
    std::fs::write(dir.path().join(format!("{ARCHIVE_FILE}.tmp")), b"partial").expect("write");

    let action = recover_meeting_dir(dir.path()).expect("recover");
    assert_eq!(action, RecoverAction::RemovedPartial);
    assert!(!dir.path().join(format!("{ARCHIVE_FILE}.tmp")).exists());
    assert!(
        me.exists() && them.exists(),
        "wavs must survive a partial-tmp recovery"
    );
}

#[test]
fn recover_finishes_a_good_interrupted_compression() {
    let dir = tempfile::tempdir().expect("tempdir");
    let me_samples = tone(1.0, 440.0, 0.3);
    let them_samples = tone(1.0, 550.0, 0.3);
    let (me, them) = meeting_dir_with(dir.path(), &me_samples, &them_samples);
    // Simulate a crash between "rename to audio.mp3" and "delete the
    // WAVs": encode straight to the final name, leaving the WAVs in
    // place too.
    let archive = dir.path().join(ARCHIVE_FILE);
    encode_stereo_archive(&me, &them, &archive, None).expect("encode");
    assert!(open_archive_reader(&archive, None).is_ok());

    let action = recover_meeting_dir(dir.path()).expect("recover");
    assert_eq!(action, RecoverAction::FinishedCompression);
    assert!(archive.exists());
    assert!(!me.exists() && !them.exists());
}

// The verified archive is renamed first. A crash or a sharing violation
// during cleanup can leave only the shorter playback spool beside it.
fn interrupted_cleanup(dir: &Path, key: Option<&AudioKey>) -> (PathBuf, PathBuf) {
    let me = dir.join(spool::ME_FILE);
    let them = dir.join(spool::THEM_FILE);
    let archive = dir.join(ARCHIVE_FILE);
    for (path, samples) in [
        (&me, tone(3.0, 440.0, 0.3)),
        (&them, tone(0.25, 550.0, 0.3)),
    ] {
        let mut writer = spool::SpoolWriter::create_with_key(path, key).unwrap();
        writer.append(&samples).unwrap();
        writer.close().unwrap();
    }
    encode_stereo_archive(&me, &them, &archive, key).unwrap();
    std::fs::remove_file(me).unwrap();
    (archive, them)
}

#[test]
fn recovery_keeps_stereo_after_the_longer_spool_was_deleted() {
    let key = AudioKey::new(1, [7; 32]);
    for key in [None, Some(&key)] {
        let dir = tempfile::tempdir().unwrap();
        let (archive, them) = interrupted_cleanup(dir.path(), key);
        if key.is_some() {
            std::fs::write(tmp_path_for(&archive), b"interrupted retry").unwrap();
            assert!(meeting_audio(dir.path()).is_none());
        }
        assert!(matches!(
            meeting_audio_with_key(dir.path(), key),
            Some(MeetingAudio::Archive(_))
        ));
        assert!(open_archive_reader(&archive, key).is_ok());
        let original = std::fs::read(&archive).unwrap();
        assert_eq!(
            recover_meeting_dir_with_key(dir.path(), key).unwrap(),
            RecoverAction::FinishedCompression
        );
        assert!(!them.exists());
        assert_eq!(
            recover_meeting_dir_with_key(dir.path(), key).unwrap(),
            RecoverAction::None
        );
        assert!(std::fs::read(&archive).unwrap() == original);
        let (left, right) = ArchiveDecoder::open_with_key(&archive, key)
            .unwrap()
            .decode_all()
            .unwrap();
        assert_eq!(left.len(), 48_000);
        assert!(rms(&left[32_000..]) > 1000.0 && rms(&right[..4000]) > 1000.0);
    }
}

#[test]
fn refinish_cannot_overwrite_stereo_from_a_leftover_spool() {
    let dir = tempfile::tempdir().unwrap();
    let (archive, _) = interrupted_cleanup(dir.path(), None);
    let original = std::fs::read(&archive).unwrap();
    assert_eq!(
        compress_meeting_dir(dir.path()).unwrap(),
        CompressOutcome::NothingToDo
    );
    assert!(std::fs::read(archive).unwrap() == original);
}

#[test]
fn exports_and_final_pass_read_the_archive_during_partial_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    interrupted_cleanup(dir.path(), None);
    let source = meeting_audio(dir.path()).unwrap();
    let (left, right) = stereo_chunks(&source).unwrap().next().unwrap().unwrap();
    assert!(rms(&left) > 1000.0 && rms(&right) > 1000.0);
    let out = dir.path().join("export.wav");
    export_mono_wav(&source, &out).unwrap();
    assert_eq!(hound::WavReader::open(&out).unwrap().duration(), 48_000);
    assert_eq!(
        export_excerpt_wav(&source, &out, 2000, 3000).unwrap(),
        16_000
    );
}

#[test]
fn a_mono_export_cannot_replace_a_surviving_spool() {
    let dir = tempfile::tempdir().unwrap();
    let (me, them) = meeting_dir_with(dir.path(), &tone(2.0, 440.0, 0.3), &[1000; 1600]);
    let archive = dir.path().join(ARCHIVE_FILE);
    export_mono_mp3(&meeting_audio(dir.path()).unwrap(), &archive).unwrap();
    std::fs::remove_file(me).unwrap();
    let (left, right) = ArchiveDecoder::open(&archive)
        .unwrap()
        .decode_all()
        .unwrap();
    assert_eq!(left.len(), 32_000);
    assert!(left == right);

    assert!(recover_meeting_dir(dir.path()).is_err());
    assert!(them.exists() && archive.exists());
    assert!(meeting_audio(dir.path()).is_none());
    assert!(open_archive_reader(&archive, None).is_err());
}

#[test]
fn recovery_preserves_ambiguous_lone_spool_and_archive_across_retries() {
    for cut in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let (archive, them) = interrupted_cleanup(dir.path(), None);
        if cut {
            // Still decodes for much longer than the surviving 250 ms WAV.
            let file = std::fs::OpenOptions::new()
                .write(true)
                .open(&archive)
                .unwrap();
            file.set_len(file.metadata().unwrap().len() / 2).unwrap();
        } else {
            std::fs::remove_file(&them).unwrap();
            write_spool(&them, &tone(3.25, 550.0, 0.3));
        }
        let original = std::fs::read(&archive).unwrap();
        let spool = std::fs::read(&them).unwrap();
        for _ in 0..2 {
            assert!(recover_meeting_dir(dir.path()).is_err());
            assert!(meeting_audio(dir.path()).is_none());
            assert!(open_archive_reader(&archive, None).is_err());
            assert_eq!(
                compress_meeting_dir(dir.path()).unwrap(),
                CompressOutcome::NothingToDo
            );
            assert!(std::fs::read(&archive).unwrap() == original);
            assert!(std::fs::read(&them).unwrap() == spool);
        }
    }
}

#[test]
fn missing_or_wrong_archive_key_preserves_both_sources() {
    let key = AudioKey::new(1, [7; 32]);
    let wrong = AudioKey::new(1, [8; 32]);
    let dir = tempfile::tempdir().unwrap();
    // A partially migrated directory can still have two readable plaintext WAVs.
    let (me, them) = meeting_dir_with(dir.path(), &[1000; 1600], &[2000; 1600]);
    let archive = dir.path().join(ARCHIVE_FILE);
    encode_stereo_archive(&me, &them, &archive, Some(&key)).unwrap();
    let original = std::fs::read(&archive).unwrap();
    for unavailable in [None, Some(&wrong)] {
        assert!(recover_meeting_dir_with_key(dir.path(), unavailable).is_err());
        // A separate legacy migration must also reject the wrong key.
        if let Some(key) = unavailable {
            assert!(migrate_meeting_dir(dir.path(), key).is_err());
            for path in [&me, &them] {
                assert!(!hark_crypto::stream::is_encrypted_file(path).unwrap());
            }
        }
        assert_eq!(
            compress_meeting_dir_with_key(dir.path(), unavailable).unwrap(),
            CompressOutcome::NothingToDo
        );
        assert!(std::fs::read(&archive).unwrap() == original);
        assert!(me.exists() && them.exists());
    }
    assert_eq!(
        recover_meeting_dir_with_key(dir.path(), Some(&key)).unwrap(),
        RecoverAction::FinishedCompression
    );
}

#[test]
fn incomplete_sources_cannot_justify_discarding_an_undecodable_archive() {
    let key = AudioKey::new(1, [7; 32]);
    let dir = tempfile::tempdir().unwrap();
    let (me, them) = meeting_dir_with(dir.path(), &[1000; 20_000], &[2000; 1600]);
    migrate_meeting_dir(dir.path(), &key).unwrap();
    let archive = dir.path().join(ARCHIVE_FILE);
    std::fs::write(&archive, b"not an MP3").unwrap();

    // Opening the stream and checking the length still succeeds: only
    // reading the earlier chunk exposes the damage.
    let mut bytes = std::fs::read(&me).unwrap();
    bytes[SPOOL_CHUNK_SIZE + 1024] ^= 1;
    std::fs::write(&me, &bytes).unwrap();
    assert_eq!(
        spool::sample_count_with_key(&me, Some(&key)).unwrap(),
        20_000
    );
    assert!(recover_meeting_dir_with_key(dir.path(), Some(&key)).is_err());
    assert!(std::fs::read(&me).unwrap() == bytes);
    assert!(them.exists() && archive.exists());

    std::fs::remove_file(&me).unwrap();
    assert!(recover_meeting_dir_with_key(dir.path(), Some(&key)).is_err());
    assert!(them.exists() && archive.exists());
}

#[test]
fn either_single_track_can_be_archived_and_recovered() {
    for track in [spool::ME_FILE, spool::THEM_FILE] {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join(track);
        let samples = tone(0.5, 440.0, 0.3);
        write_spool(&wav, &samples);
        assert!(matches!(
            meeting_audio(dir.path()),
            Some(MeetingAudio::Spools { .. })
        ));
        compress_meeting_dir(dir.path()).unwrap();
        write_spool(&wav, &samples);
        assert_eq!(
            recover_meeting_dir(dir.path()).unwrap(),
            RecoverAction::FinishedCompression
        );
        assert!(!wav.exists());
        let (l, r) = ArchiveDecoder::open(&dir.path().join(ARCHIVE_FILE))
            .unwrap()
            .decode_all()
            .unwrap();
        let (recorded, silent) = if track == spool::ME_FILE {
            (l, r)
        } else {
            (r, l)
        };
        assert_eq!(recorded.len(), samples.len());
        assert!(rms(&recorded) > 1000.0 && rms(&silent) < 1.0);
    }
}

#[test]
fn recover_discards_a_bad_interrupted_archive_and_keeps_the_wavs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (me, them) = meeting_dir_with(dir.path(), &tone(1.0, 440.0, 0.3), &tone(1.0, 550.0, 0.3));
    std::fs::write(dir.path().join(ARCHIVE_FILE), b"not an mp3").expect("write");

    let action = recover_meeting_dir(dir.path()).expect("recover");
    assert_eq!(action, RecoverAction::DiscardedBadArchive);
    assert!(!dir.path().join(ARCHIVE_FILE).exists());
    assert!(
        me.exists() && them.exists(),
        "wavs must survive a discarded bad archive"
    );
    assert_eq!(
        recover_meeting_dir(dir.path()).unwrap(),
        RecoverAction::None
    );
    assert!(matches!(
        compress_meeting_dir(dir.path()).unwrap(),
        CompressOutcome::Compressed { .. }
    ));
    verify_mp3(&dir.path().join(ARCHIVE_FILE), 16_000).unwrap();
}

#[test]
fn recover_does_nothing_when_there_is_nothing_to_recover() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(
        recover_meeting_dir(dir.path()).expect("recover"),
        RecoverAction::None
    );

    // With only WAVs, compression hasn't started.
    let wavs_only = tempfile::tempdir().expect("tempdir");
    meeting_dir_with(
        wavs_only.path(),
        &tone(0.2, 440.0, 0.3),
        &tone(0.2, 440.0, 0.3),
    );
    assert_eq!(
        recover_meeting_dir(wavs_only.path()).expect("recover"),
        RecoverAction::None
    );
}

#[test]
fn mix_mono_of_two_full_scale_channels_never_clips_or_wraps() {
    // The arithmetic itself, isolated from lossy MP3 round-tripping
    // (which is free to introduce its own ringing on a signal this
    // extreme, and is not what "never clips" is about here).
    let n = 8;
    assert_eq!(
        mix_mono(&vec![i16::MAX; n], &vec![i16::MAX; n]),
        vec![i16::MAX; n]
    );
    assert_eq!(
        mix_mono(&vec![i16::MIN; n], &vec![i16::MIN; n]),
        vec![i16::MIN; n]
    );
    // Opposite extremes: (32767 + -32768) / 2 truncates to 0, not a
    // wrapped negative number.
    assert_eq!(
        mix_mono(&vec![i16::MAX; n], &vec![i16::MIN; n]),
        vec![0i16; n]
    );
}

#[test]
fn mono_wav_export_matches_the_mix() {
    let dir = tempfile::tempdir().expect("tempdir");
    let me_samples = tone(0.5, 440.0, 0.5);
    let them_samples = vec![0i16; me_samples.len()];
    let (me, them) = meeting_dir_with(dir.path(), &me_samples, &them_samples);

    let out = dir.path().join("share.wav");
    export_mono_wav(
        &MeetingAudio::Spools {
            me: me.clone(),
            them: them.clone(),
        },
        &out,
    )
    .expect("export");

    let mut reader = hound::WavReader::open(&out).expect("open wav");
    let spec = reader.spec();
    assert_eq!(
        (spec.channels, spec.sample_rate, spec.bits_per_sample),
        (1, 16_000, 16)
    );
    let samples: Vec<i16> = reader
        .samples::<i16>()
        .map(|s| s.expect("sample"))
        .collect();
    assert_eq!(samples.len(), me_samples.len());
    // them is silence, so the mix is me / 2.
    let expected: Vec<i16> = me_samples.iter().map(|&s| s / 2).collect();
    assert_eq!(samples, expected);
}

#[test]
fn full_exports_preserve_unrelated_temporary_files() {
    let dir = tempfile::tempdir().unwrap();
    let (me, them) = meeting_dir_with(dir.path(), &[1000; 1600], &[0; 1600]);
    let src = MeetingAudio::Spools { me, them };
    for extension in ["wav", "mp3"] {
        let out = dir.path().join(format!("share.{extension}"));
        let unrelated = tmp_path_for(&out);
        std::fs::write(&unrelated, b"unrelated work").unwrap();
        if extension == "wav" {
            export_mono_wav(&src, &out).unwrap();
            assert_eq!(hound::WavReader::open(&out).unwrap().duration(), 1600);
        } else {
            export_mono_mp3(&src, &out).unwrap();
            assert_eq!(
                ArchiveDecoder::open(&out)
                    .unwrap()
                    .decode_all()
                    .unwrap()
                    .0
                    .len(),
                1600
            );
        }
        assert_eq!(std::fs::read(unrelated).unwrap(), b"unrelated work");
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 6);
}

#[test]
fn failed_full_exports_preserve_destination_and_remove_owned_partials() {
    let dir = tempfile::tempdir().unwrap();
    let broken = dir.path().join("broken.mp3");
    std::fs::write(&broken, b"not an MP3").unwrap();
    let src = MeetingAudio::Archive(broken);
    for extension in ["wav", "mp3"] {
        let out = dir.path().join(format!("share.{extension}"));
        let unrelated = tmp_path_for(&out);
        std::fs::write(&out, b"previous export").unwrap();
        std::fs::write(&unrelated, b"unrelated work").unwrap();
        let result = if extension == "wav" {
            export_mono_wav(&src, &out)
        } else {
            export_mono_mp3(&src, &out)
        };
        assert!(result.is_err());
        assert_eq!(std::fs::read(&out).unwrap(), b"previous export");
        assert_eq!(std::fs::read(&unrelated).unwrap(), b"unrelated work");
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 5);
}

#[test]
fn failed_full_export_renames_remove_owned_partials() {
    let dir = tempfile::tempdir().unwrap();
    let (me, them) = meeting_dir_with(dir.path(), &[1000; 1600], &[0; 1600]);
    let src = MeetingAudio::Spools { me, them };
    for extension in ["wav", "mp3"] {
        let out = dir.path().join(format!("share.{extension}"));
        std::fs::create_dir(&out).unwrap();
        std::fs::write(out.join("keep"), b"existing directory").unwrap();
        let result = if extension == "wav" {
            export_mono_wav(&src, &out)
        } else {
            export_mono_mp3(&src, &out)
        };
        assert!(result.is_err());
        assert_eq!(
            std::fs::read(out.join("keep")).unwrap(),
            b"existing directory"
        );
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 4);
}

#[test]
fn export_from_an_archive_source_works() {
    let dir = tempfile::tempdir().expect("tempdir");
    meeting_dir_with(dir.path(), &tone(1.0, 440.0, 0.4), &tone(1.0, 550.0, 0.4));
    compress_meeting_dir(dir.path()).expect("compress");

    let archive_path = dir.path().join(ARCHIVE_FILE);
    let out = dir.path().join("share.mp3");
    export_mono_mp3(&MeetingAudio::Archive(archive_path), &out).expect("export from archive");
    assert!(out.metadata().expect("meta").len() > 0);
}

#[test]
fn meeting_audio_prefers_spools_then_archive_then_none() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert!(meeting_audio(dir.path()).is_none());

    let (me, them) = meeting_dir_with(dir.path(), &tone(0.2, 440.0, 0.3), &tone(0.2, 440.0, 0.3));
    assert!(matches!(
        meeting_audio(dir.path()),
        Some(MeetingAudio::Spools { .. })
    ));

    // A stray archive alongside intact spools does not win: the spools
    // are the source of truth until they are actually deleted.
    std::fs::write(dir.path().join(ARCHIVE_FILE), b"not an mp3").expect("write");
    assert!(open_archive_reader(&dir.path().join(ARCHIVE_FILE), None).is_err());
    assert!(matches!(
        meeting_audio(dir.path()),
        Some(MeetingAudio::Spools { .. })
    ));

    std::fs::remove_file(&me).expect("remove");
    std::fs::remove_file(&them).expect("remove");
    assert!(matches!(
        meeting_audio(dir.path()),
        Some(MeetingAudio::Archive(_))
    ));

    std::fs::remove_file(dir.path().join(ARCHIVE_FILE)).expect("remove");
    assert!(meeting_audio(dir.path()).is_none());
}

/// An in-memory file that counts write calls, can stall on each one, and is
/// "full" past `capacity` bytes.
struct TestDisk {
    file: io::Cursor<Vec<u8>>,
    writes: usize,
    capacity: usize,
    stall: std::time::Duration,
}

impl TestDisk {
    fn new(capacity: usize) -> Self {
        Self {
            file: io::Cursor::new(Vec::new()),
            writes: 0,
            capacity,
            stall: std::time::Duration::ZERO,
        }
    }
}

impl Write for &mut TestDisk {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.writes += 1;
        std::thread::sleep(self.stall);
        if self.file.position() as usize + buf.len() > self.capacity {
            return Err(io::ErrorKind::StorageFull.into());
        }
        self.file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for &mut TestDisk {
    fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
        self.file.seek(pos)
    }
}

fn write_wav(disk: &mut TestDisk, samples: &[i16]) -> Result<(), EncodeError> {
    let mut writer = mono_wav_writer(disk)?;
    for &s in samples {
        writer.write_sample(s).map_err(io::Error::other)?;
    }
    writer.finalize().map_err(io::Error::other)?;
    Ok(())
}

#[test]
fn buffered_wav_is_byte_identical_and_writes_in_blocks_on_a_slow_disk() {
    let samples = tone(20.0, 440.0, 0.5);
    let mut plain = io::Cursor::new(Vec::new());
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: spool::SPOOL_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut unbuffered = hound::WavWriter::new(&mut plain, spec).unwrap();
    for &s in &samples {
        unbuffered.write_sample(s).unwrap();
    }
    unbuffered.finalize().unwrap();

    let mut disk = TestDisk::new(usize::MAX);
    disk.stall = std::time::Duration::from_millis(1);
    write_wav(&mut disk, &samples).unwrap();
    assert!(disk.file.get_ref() == plain.get_ref());
    // The blocks, plus the partial last one and the two header size fields.
    let blocks = plain.get_ref().len() / WAV_WRITE_BUFFER;
    assert!(disk.writes <= blocks + 4, "{} writes", disk.writes);
}

#[test]
fn a_full_disk_fails_the_wav_wherever_it_runs_out() {
    let samples = tone(5.0, 440.0, 0.5);
    let total = 44 + samples.len() * 2;
    // Nothing fits; full mid-file; full only when the last buffer is flushed.
    for capacity in [0, 1000, WAV_WRITE_BUFFER, total - 1] {
        let error = write_wav(&mut TestDisk::new(capacity), &samples);
        assert!(error.is_err(), "capacity {capacity} of {total}");
    }
    write_wav(&mut TestDisk::new(total), &samples).unwrap();
}
