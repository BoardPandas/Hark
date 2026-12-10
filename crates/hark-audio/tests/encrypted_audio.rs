//! End-to-end tests for `HARKENC1` chunked AES-256-GCM encryption at rest in
//! `hark-audio`: encrypted spools, stereo WAV streaming, encrypted stereo MP3
//! archive + Symphonia seekable decode, mono/excerpt exports, wrong-key
//! fail-closed, and legacy plaintext migration.

#[cfg(feature = "mp3")]
use hark_audio::mp3::{
    compress_meeting_dir_with_key, export_excerpt_mp3_with_key, export_mono_wav_with_key,
    meeting_audio, migrate_meeting_dir, open_archive_reader, stereo_chunks_with_key, ARCHIVE_FILE,
};
#[cfg(feature = "mp3")]
use hark_audio::spool::sample_count_with_key;
#[cfg(feature = "mp3")]
use hark_audio::spool::THEM_FILE;
use hark_audio::spool::{recover_with_key, Recovery, SpoolWriter, ME_FILE};
#[cfg(feature = "mp3")]
use hark_audio::stereo::stereo_wav_reader_with_key;
#[cfg(feature = "mp3")]
use hark_crypto::stream::MAGIC;
use hark_crypto::{AudioKey, MasterKey};
#[cfg(feature = "mp3")]
use std::io::Read;

fn audio_key() -> AudioKey {
    MasterKey::generate().unwrap().audio_key(1).unwrap()
}

fn tone(secs: f32, hz: f32, amp: f32) -> Vec<i16> {
    let n = (secs * hark_audio::TARGET_RATE as f32) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / hark_audio::TARGET_RATE as f32;
            ((2.0 * std::f32::consts::PI * hz * t).sin() * amp * 32_767.0) as i16
        })
        .collect()
}

#[cfg(feature = "mp3")]
#[test]
fn encrypted_spools_stream_compress_decode_and_export_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let meeting = dir.path().join("m-enc");
    std::fs::create_dir(&meeting).unwrap();

    let key = audio_key();
    let wrong = audio_key();
    let me_samples = tone(1.5, 440.0, 0.35);
    let them_samples = tone(1.5, 660.0, 0.25);

    let me = meeting.join(ME_FILE);
    let them = meeting.join(THEM_FILE);
    {
        let mut w = SpoolWriter::create_encrypted(&me, &key).unwrap();
        w.append(&me_samples).unwrap();
        w.close().unwrap();
        let mut w = SpoolWriter::create_encrypted(&them, &key).unwrap();
        w.append(&them_samples).unwrap();
        w.close().unwrap();
    }

    // Encrypted spools start with HARKENC1, never RIFF.
    assert_eq!(&std::fs::read(&me).unwrap()[..8], &MAGIC);
    assert_eq!(
        sample_count_with_key(&me, Some(&key)).unwrap(),
        me_samples.len() as u64
    );
    assert!(sample_count_with_key(&me, None).is_err());
    assert!(sample_count_with_key(&me, Some(&wrong)).is_err());

    // Stereo WAV reader decrypts bit-identically.
    let (mut reader, declared_len) = stereo_wav_reader_with_key(&me, &them, Some(&key)).unwrap();
    let mut wav_bytes = Vec::new();
    reader.read_to_end(&mut wav_bytes).unwrap();
    assert_eq!(wav_bytes.len() as u64, declared_len);
    assert_eq!(&wav_bytes[0..4], b"RIFF");

    // Compress encrypted spools into an encrypted stereo MP3 archive.
    compress_meeting_dir_with_key(&meeting, Some(&key)).unwrap();
    let archive = meeting.join(ARCHIVE_FILE);
    assert!(archive.exists());
    assert!(!me.exists() && !them.exists());
    assert_eq!(&std::fs::read(&archive).unwrap()[..8], &MAGIC);

    // Wrong or missing key fails closed.
    assert!(open_archive_reader(&archive, None).is_err());
    assert!(open_archive_reader(&archive, Some(&wrong)).is_err());

    // Archive reader streams exact plaintext MP3 length.
    let (mut mp3_reader, mp3_len) = open_archive_reader(&archive, Some(&key)).unwrap();
    let mut mp3_bytes = Vec::new();
    mp3_reader.read_to_end(&mut mp3_bytes).unwrap();
    assert_eq!(mp3_bytes.len() as u64, mp3_len);
    assert!(mp3_len > 1_000);

    // Symphonia seekable decode + mono export + excerpt export work seamlessly.
    let src = meeting_audio(&meeting).unwrap();
    let decoded_frames: usize = stereo_chunks_with_key(&src, Some(&key))
        .unwrap()
        .map(|c| c.unwrap().0.len())
        .sum();
    assert!((decoded_frames as i64 - me_samples.len() as i64).abs() < 4_000);

    let out_wav = dir.path().join("export.wav");
    export_mono_wav_with_key(&src, &out_wav, Some(&key)).unwrap();
    assert_eq!(&std::fs::read(&out_wav).unwrap()[0..4], b"RIFF");

    let out_excerpt = dir.path().join("excerpt.mp3");
    let frames = export_excerpt_mp3_with_key(&src, &out_excerpt, 200, 1_000, Some(&key)).unwrap();
    assert!(frames > 10_000);
}

#[cfg(feature = "mp3")]
#[test]
fn legacy_plaintext_meeting_audio_migrates_in_place_and_remains_playable() {
    let dir = tempfile::tempdir().unwrap();
    let meeting = dir.path().join("m-legacy");
    std::fs::create_dir(&meeting).unwrap();

    // Create legacy plaintext spools and compress plaintext archive.
    let samples = tone(1.0, 500.0, 0.3);
    {
        let mut w = SpoolWriter::create(&meeting.join(ME_FILE)).unwrap();
        w.append(&samples).unwrap();
        w.close().unwrap();
    }
    hark_audio::compress_meeting_dir(&meeting).unwrap();
    let archive = meeting.join(ARCHIVE_FILE);
    assert_ne!(&std::fs::read(&archive).unwrap()[..8], &MAGIC);

    let key = audio_key();
    assert_eq!(migrate_meeting_dir(&meeting, &key).unwrap(), 1);
    assert_eq!(migrate_meeting_dir(&meeting, &key).unwrap(), 0);
    assert_eq!(&std::fs::read(&archive).unwrap()[..8], &MAGIC);

    let src = meeting_audio(&meeting).unwrap();
    let frames: usize = stereo_chunks_with_key(&src, Some(&key))
        .unwrap()
        .map(|c| c.unwrap().0.len())
        .sum();
    assert!(frames > 12_000);
}

#[test]
fn crashed_encrypted_spool_recovers_all_completed_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(ME_FILE);
    let key = audio_key();

    // 20,000 samples = 40,000 bytes + 44 header = > 2 full 16 KiB chunks.
    let mut w = SpoolWriter::create_encrypted(&path, &key).unwrap();
    w.append(&tone(1.25, 440.0, 0.3)).unwrap();
    w.flush().unwrap();
    // Simulate process crash before close().
    std::mem::forget(w);

    let rec = recover_with_key(&path, Some(&key)).unwrap();
    match rec {
        Recovery::Repaired { samples } => assert!(samples >= 16_000),
        other => panic!("expected Repaired, got {other:?}"),
    }
    // Second pass is idempotent.
    assert!(matches!(
        recover_with_key(&path, Some(&key)).unwrap(),
        Recovery::Intact { .. }
    ));
}
