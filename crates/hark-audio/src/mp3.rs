//! Meeting audio sharing and archiving include a mono share export
//! (40 kbps MP3 or 16 kHz WAV mixdown) and the one-file stereo 64 kbps MP3
//! archive that replaces the two WAV spools once a meeting is processed.
//!
//! LAME mode matters: the archive uses `Mode::Stereo`, never
//! `Mode::JointStereo` -- joint stereo shares bits between channels and
//! leaks one side into the other at about -96 dBFS, which would corrupt a
//! re-run through Deepgram multichannel. `Mode::Stereo` keeps the sides
//! bit-independent.
//!
//! Every `encode_to_vec`/`flush_to_vec` call reserves its buffer first
//! (LL-G HIGH `mp3lame-encode-to-vec-no-reserve.md`): those helpers pass the
//! `Vec`'s spare capacity straight to LAME, and LAME reads a spare capacity
//! of 0 as "unbounded" rather than "none available".

use hark_crypto::stream::{
    encrypt_file_in_place, is_encrypted_file, ChunkedEncryptWriter, ARCHIVE_CHUNK_SIZE,
    SPOOL_CHUNK_SIZE,
};
use hark_crypto::AudioKey;
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, Write};
use std::path::{Path, PathBuf};

use mp3lame_encoder::{Bitrate, DualPcm, Encoder as LameEncoder, FlushGap, Mode, MonoPcm, Quality};

use crate::spool;
use crate::stereo::{self, SpoolPairChunks, StereoChunk};

mod decode;
mod excerpt;
mod pending;
use decode::{ArchiveDecoder, AudioFile};
pub use excerpt::{
    export_excerpt_mp3, export_excerpt_mp3_with_key, export_excerpt_wav,
    export_excerpt_wav_with_key,
};
use pending::PendingFile;

/// The archive file name inside a meeting's directory.
pub const ARCHIVE_FILE: &str = "audio.mp3";

/// Frames (samples per channel) handled per encode/decode step. Bounds
/// memory to a small multiple of this regardless of meeting length.
const CHUNK_FRAMES: usize = 4096;

// At 16 kHz, a 32 kbps mono frame is too small for LAME's gapless tag,
// so LAME silently omits it. 40 kbps is the smallest CBR rate that fits.
const MONO_EXPORT_BITRATE: Bitrate = Bitrate::Kbps40;

/// A bounded decoder for saved meeting audio, always 16 kHz PCM. Each item
/// owns at most 4096 frames per channel, with shorter final chunks.
pub struct MeetingAudioChunks {
    source: MixSource,
    finished: bool,
}

pub fn stereo_chunks(src: &MeetingAudio) -> Result<MeetingAudioChunks, EncodeError> {
    stereo_chunks_with_key(src, None)
}

/// [`stereo_chunks`] supporting `HARKENC1` encrypted meeting audio.
pub fn stereo_chunks_with_key(
    src: &MeetingAudio,
    audio_key: Option<&AudioKey>,
) -> Result<MeetingAudioChunks, EncodeError> {
    Ok(MeetingAudioChunks {
        source: MixSource::open_with_key(src, audio_key)?,
        finished: false,
    })
}

/// Stream a saved MP3 archive (`audio.mp3`, either `HARKENC1` encrypted or
/// legacy plaintext) as decrypted MP3 bytes with exact `Content-Length`.
pub fn open_archive_reader(
    path: &Path,
    audio_key: Option<&AudioKey>,
) -> io::Result<(Box<dyn Read + Send>, u64)> {
    // Deepgram opens the MP3 directly, bypassing the export source picker.
    if path.file_name().is_some_and(|name| name == ARCHIVE_FILE) {
        verify_archive_for_read(path, audio_key).map_err(io::Error::other)?;
    }
    let file = AudioFile::open(path, audio_key)?;
    let len = file.len();
    Ok((Box::new(file), len))
}

impl Iterator for MeetingAudioChunks {
    type Item = Result<(Vec<i16>, Vec<i16>), EncodeError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.finished {
            return None;
        }
        match self.source.next_chunk() {
            Ok(Some(chunk)) => Some(Ok(chunk)),
            Ok(None) => {
                self.finished = true;
                None
            }
            Err(error) => {
                self.finished = true;
                Some(Err(error))
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("LAME encoder error: {0}")]
    Lame(String),
    #[error("MP3 decode error: {0}")]
    Decode(String),
    #[error("archive verification failed: {0}")]
    Verify(String),
}

/// Where a meeting's audio currently lives.
pub enum MeetingAudio {
    /// The two lossless WAV spools, not yet compressed.
    Spools { me: PathBuf, them: PathBuf },
    /// The compressed stereo archive. Cleanup may still be pending.
    Archive(PathBuf),
}

/// Prefer intact spools. Once either is gone the archive may be the only
/// copy of that channel, even if deleting the other spool failed.
pub fn meeting_audio(dir: &Path) -> Option<MeetingAudio> {
    meeting_audio_with_key(dir, None)
}

/// A lone WAV beside an archive may mean either cleanup failed or recovery
/// rejected the archive. Verify this unusual case before selecting a source.
pub fn meeting_audio_with_key(dir: &Path, audio_key: Option<&AudioKey>) -> Option<MeetingAudio> {
    let me = dir.join(spool::ME_FILE);
    let them = dir.join(spool::THEM_FILE);
    let archive = dir.join(ARCHIVE_FILE);
    let mic = file_len(&me).ok()?.is_some();
    let playback = file_len(&them).ok()?.is_some();
    if !(mic && playback) && file_len(&archive).ok()?.is_some() {
        if mic || playback {
            verify_archive_for_read(&archive, audio_key).ok()?;
        }
        return Some(MeetingAudio::Archive(archive));
    }
    (mic || playback).then_some(MeetingAudio::Spools { me, them })
}

/// Shareable 40 kbps mono MP3 with gapless timing metadata.
/// The mix averages both channels equally without clipping.
pub fn export_mono_mp3(src: &MeetingAudio, out: &Path) -> Result<(), EncodeError> {
    export_mono_mp3_with_key(src, out, None)
}

/// [`export_mono_mp3`] supporting `HARKENC1` encrypted meeting audio.
pub fn export_mono_mp3_with_key(
    src: &MeetingAudio,
    out: &Path,
    audio_key: Option<&AudioKey>,
) -> Result<(), EncodeError> {
    let mut encoder = lame_builder(1, Mode::Mono, MONO_EXPORT_BITRATE)?;
    let mut mix = MixSource::open_with_key(src, audio_key)?;
    let mut buf = Vec::new();
    while let Some((l, r)) = mix.next_chunk()? {
        let mono = mix_mono(&l, &r);
        buf.reserve(mp3lame_encoder::max_required_buffer_size(mono.len()));
        encoder
            .encode_to_vec(MonoPcm(&mono), &mut buf)
            .map_err(|e| EncodeError::Lame(e.to_string()))?;
    }
    finish_lame(&mut encoder, &mut buf)?;
    let (pending, mut file) = PendingFile::new(out)?;
    file.write_all(&buf)?;
    drop(file);
    pending.commit(out)?;
    Ok(())
}

/// Shareable mono 16 kHz i16 WAV mixdown, same mix as [`export_mono_mp3`].
pub fn export_mono_wav(src: &MeetingAudio, out: &Path) -> Result<(), EncodeError> {
    export_mono_wav_with_key(src, out, None)
}

/// [`export_mono_wav`] supporting `HARKENC1` encrypted meeting audio.
pub fn export_mono_wav_with_key(
    src: &MeetingAudio,
    out: &Path,
    audio_key: Option<&AudioKey>,
) -> Result<(), EncodeError> {
    let (pending, file) = PendingFile::new(out)?;
    {
        let mut writer = mono_wav_writer(file)?;
        let mut mix = MixSource::open_with_key(src, audio_key)?;
        while let Some((l, r)) = mix.next_chunk()? {
            for s in mix_mono(&l, &r) {
                writer.write_sample(s).map_err(io::Error::other)?;
            }
        }
        // Flushes the buffer too, so a full disk is reported here at the latest.
        writer.finalize().map_err(io::Error::other)?;
    }
    pending.commit(out)?;
    Ok(())
}

/// The outcome of [`compress_meeting_dir`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressOutcome {
    Compressed {
        archive_bytes: u64,
        wav_bytes_freed: u64,
    },
    /// Nothing was recorded, or an archive is already present.
    NothingToDo,
}

/// `me.wav` + `them.wav` -> `audio.mp3.tmp` (stereo 64 kbps, LAME `STEREO`
/// mode), fsync, verify against the WAVs' combined length, rename to
/// `audio.mp3`, then delete the WAVs. After publication only startup
/// recovery may reconcile an archive with leftover spools.
pub fn compress_meeting_dir(dir: &Path) -> Result<CompressOutcome, EncodeError> {
    compress_meeting_dir_with_key(dir, None)
}

/// [`compress_meeting_dir`] writing `HARKENC1` encrypted `audio.mp3` when
/// `audio_key` is `Some`, and transparently reading encrypted or plaintext
/// spools.
pub fn compress_meeting_dir_with_key(
    dir: &Path,
    audio_key: Option<&AudioKey>,
) -> Result<CompressOutcome, EncodeError> {
    // A resumed finisher runs even after recovery errors. Never replace a
    // published archive with what may be only one of its original channels.
    let archive = dir.join(ARCHIVE_FILE);
    if file_len(&archive)?.is_some() {
        return Ok(CompressOutcome::NothingToDo);
    }
    let me = dir.join(spool::ME_FILE);
    let them = dir.join(spool::THEM_FILE);
    let (mic, playback) = (file_len(&me)?, file_len(&them)?);
    if mic.is_none() && playback.is_none() {
        return Ok(CompressOutcome::NothingToDo);
    }

    let expected_frames = stereo::spool_pair_frames_with_key(&me, &them, audio_key)?;
    let wav_bytes_freed = mic.unwrap_or(0) + playback.unwrap_or(0);

    let tmp = dir.join(format!("{ARCHIVE_FILE}.tmp"));
    let outcome = encode_stereo_archive(&me, &them, &tmp, audio_key)
        .and_then(|()| archive_frames(&tmp, audio_key))
        .and_then(|frames| check_duration(frames, expected_frames));
    if let Err(e) = outcome {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }

    std::fs::rename(&tmp, &archive)?;
    if mic.is_some() {
        std::fs::remove_file(&me)?;
    }
    if playback.is_some() {
        std::fs::remove_file(&them)?;
    }
    let archive_bytes = std::fs::metadata(&archive)?.len();
    Ok(CompressOutcome::Compressed {
        archive_bytes,
        wav_bytes_freed,
    })
}

/// What [`recover_meeting_dir`] found and did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoverAction {
    /// Nothing needed doing.
    None,
    /// An interrupted `audio.mp3.tmp` was removed; the WAVs are intact and
    /// compression can re-run later.
    RemovedPartial,
    /// The archive from an interrupted run was already good: the WAVs it
    /// was compressed from are now deleted.
    FinishedCompression,
    /// The archive from an interrupted run was corrupt: it was deleted, and
    /// the WAVs are kept so compression can re-run.
    DiscardedBadArchive,
}

/// Startup recovery for one meeting directory. Must run before
/// [`meeting_audio`] or [`compress_meeting_dir`] are trusted on a directory
/// that might have crashed mid-compression.
pub fn recover_meeting_dir(dir: &Path) -> Result<RecoverAction, EncodeError> {
    recover_meeting_dir_with_key(dir, None)
}

/// [`recover_meeting_dir`] supporting `HARKENC1` encrypted archives and spools,
/// plus removing any interrupted `*.enc.tmp` legacy-migration leftovers.
pub fn recover_meeting_dir_with_key(
    dir: &Path,
    audio_key: Option<&AudioKey>,
) -> Result<RecoverAction, EncodeError> {
    for name in [ARCHIVE_FILE, spool::ME_FILE, spool::THEM_FILE] {
        let _ = std::fs::remove_file(dir.join(format!("{name}.enc.tmp")));
    }

    let tmp = dir.join(format!("{ARCHIVE_FILE}.tmp"));
    let partial = if tmp.try_exists()? {
        std::fs::remove_file(&tmp)?;
        RecoverAction::RemovedPartial
    } else {
        RecoverAction::None
    };

    let archive = dir.join(ARCHIVE_FILE);
    if file_len(&archive)?.is_none() {
        return Ok(partial);
    }
    let me = dir.join(spool::ME_FILE);
    let them = dir.join(spool::THEM_FILE);
    let mic = checked_spool_frames(&me, audio_key)?;
    let playback = checked_spool_frames(&them, audio_key)?;
    let Some(expected) = mic.max(playback) else {
        return Ok(partial);
    };
    if mic.is_none() || playback.is_none() {
        verify_against_survivor(&archive, expected, audio_key)?;
    } else {
        match archive_frames(&archive, audio_key) {
            Ok(n) if check_duration(n, expected).is_ok() => {}
            Ok(n) if n > expected => {
                return Err(EncodeError::Verify(
                    "archive extends beyond both spools".into(),
                ));
            }
            Err(e @ EncodeError::Io(_)) => return Err(e),
            _ => {
                // Probing can mask a failed read as an unrecognized format.
                // Authenticate every chunk before discarding the archive.
                let mut file = AudioFile::open(&archive, audio_key)?;
                if expected == 0 || io::copy(&mut file, &mut io::sink())? != file.len() {
                    return Err(EncodeError::Verify("incomplete recording sources".into()));
                }
                drop(file);
                std::fs::remove_file(&archive)?;
                return Ok(RecoverAction::DiscardedBadArchive);
            }
        }
    }
    if mic.is_some() {
        std::fs::remove_file(&me)?;
    }
    if playback.is_some() {
        std::fs::remove_file(&them)?;
    }
    Ok(RecoverAction::FinishedCompression)
}

/// Atomically encrypt any legacy plaintext `audio.mp3`, `me.wav`, or `them.wav`
/// inside `dir` using `HARKENC1`. Returns how many files were migrated.
pub fn migrate_meeting_dir(dir: &Path, audio_key: &AudioKey) -> Result<usize, EncodeError> {
    let mut legacy = Vec::new();
    let mut encrypted = Vec::new();
    for (name, chunk_size) in [
        (ARCHIVE_FILE, ARCHIVE_CHUNK_SIZE),
        (spool::ME_FILE, SPOOL_CHUNK_SIZE),
        (spool::THEM_FILE, SPOOL_CHUNK_SIZE),
    ] {
        let path = dir.join(name);
        if file_len(&path)?.is_none() {
            continue;
        }
        if is_encrypted_file(&path)? {
            encrypted.push(path);
        } else {
            legacy.push((path, chunk_size));
        }
    }
    if legacy.is_empty() {
        return Ok(0);
    }
    // Check the key in a partially migrated directory before rewriting
    // any remaining plaintext.
    for path in encrypted {
        AudioFile::open(&path, Some(audio_key))?;
    }
    let mut migrated = 0;
    for (path, chunk_size) in legacy {
        if encrypt_file_in_place(&path, audio_key, chunk_size)
            .map_err(|e| EncodeError::Verify(e.to_string()))?
        {
            migrated += 1;
        }
    }
    Ok(migrated)
}

/// Decode fully; `Ok` if it decodes and its duration is within ±1 s of
/// `expected_frames` at 16 kHz.
pub fn verify_mp3(path: &Path, expected_frames: u64) -> Result<(), EncodeError> {
    verify_mp3_with_key(path, expected_frames, None)
}

/// [`verify_mp3`] supporting `HARKENC1` encrypted archives.
pub fn verify_mp3_with_key(
    path: &Path,
    expected_frames: u64,
    audio_key: Option<&AudioKey>,
) -> Result<(), EncodeError> {
    let frames = ArchiveDecoder::open_with_key(path, audio_key)?.verified_frames(false)?;
    check_duration(frames, expected_frames)
}

fn archive_frames(path: &Path, key: Option<&AudioKey>) -> Result<u64, EncodeError> {
    ArchiveDecoder::open_with_key(path, key)?.verified_frames(true)
}

// A published archive with no spools is the ordinary streaming path.
// Only conflicts need an extra decode before export or upload.
fn verify_archive_for_read(path: &Path, key: Option<&AudioKey>) -> Result<(), EncodeError> {
    let mic = checked_spool_frames(&path.with_file_name(spool::ME_FILE), key)?;
    let playback = checked_spool_frames(&path.with_file_name(spool::THEM_FILE), key)?;
    match (mic, playback) {
        (None, None) => Ok(()),
        (Some(a), Some(b)) => check_duration(archive_frames(path, key)?, a.max(b)),
        (Some(n), None) | (None, Some(n)) => verify_against_survivor(path, n, key),
    }
}

// A lone WAV is only a lower bound. Its missing partner may have extended
// the recording by minutes, and cannot be reconstructed.
fn verify_against_survivor(
    path: &Path,
    minimum: u64,
    key: Option<&AudioKey>,
) -> Result<(), EncodeError> {
    if archive_frames(path, key)? < minimum {
        return Err(EncodeError::Verify(
            "archive ends before the surviving spool".into(),
        ));
    }
    Ok(())
}

fn check_duration(frames: u64, expected_frames: u64) -> Result<(), EncodeError> {
    let diff = frames.abs_diff(expected_frames);
    if diff > spool::SPOOL_RATE as u64 {
        return Err(EncodeError::Verify(format!(
            "decoded {frames} frames, expected {expected_frames} (diff {diff} exceeds the \
             {}-frame / 1 s tolerance)",
            spool::SPOOL_RATE
        )));
    }
    Ok(())
}

fn file_len(path: &Path) -> io::Result<Option<u64>> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(Some(m.len())),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a regular audio file",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Recovery alone may discard an existing archive. A length check only
/// authenticates the final encrypted chunk, so check the source end to end.
fn checked_spool_frames(path: &Path, key: Option<&AudioKey>) -> Result<Option<u64>, EncodeError> {
    if file_len(path)?.is_none() {
        return Ok(None);
    }
    let mut reader = AudioFile::open(path, key)?;
    let mut header = [0; spool::HEADER_LEN as usize];
    reader.read_exact(&mut header)?;
    let wav = hound::WavReader::new(&header[..]).map_err(io::Error::other)?;
    let spec = wav.spec();
    // Encrypted spools retain the writer's initial zero-size WAV header.
    let bytes = io::copy(&mut reader, &mut io::sink())?;
    if spec.channels != 1
        || spec.sample_rate != spool::SPOOL_RATE
        || spec.bits_per_sample != 16
        || !bytes.is_multiple_of(2)
        || (wav.duration() != 0 && u64::from(wav.duration()) != bytes / 2)
        || bytes + spool::HEADER_LEN != reader.len()
    {
        return Err(EncodeError::Verify("invalid meeting spool".into()));
    }
    Ok(Some(bytes / 2))
}

/// Bytes gathered per write of a WAV export, the same as a plaintext spool.
const WAV_WRITE_BUFFER: usize = 64 * 1024;

/// A mono 16 kHz i16 WAV writer over `out`. hound issues one write per sample,
/// so `out` has to be buffered. Callers must `finalize()`: it is what flushes
/// the last buffer and reports its failure; dropping the writer hides it.
fn mono_wav_writer<W: Write + Seek>(out: W) -> Result<hound::WavWriter<BufWriter<W>>, EncodeError> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: spool::SPOOL_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let out = BufWriter::with_capacity(WAV_WRITE_BUFFER, out);
    Ok(hound::WavWriter::new(out, spec).map_err(io::Error::other)?)
}

/// (L + R) / 2. The sum of two `i16`s always fits an `i32`, and halving it
/// always fits back in an `i16` (the extremes are ±32768/±32767 exactly), so
/// this never needs to clamp.
fn mix_mono(l: &[i16], r: &[i16]) -> Vec<i16> {
    l.iter()
        .zip(r)
        .map(|(&a, &b)| ((a as i32 + b as i32) / 2) as i16)
        .collect()
}

fn lame_builder(channels: u8, mode: Mode, brate: Bitrate) -> Result<LameEncoder, EncodeError> {
    let mut b = mp3lame_encoder::Builder::new()
        .ok_or_else(|| EncodeError::Lame("failed to allocate a LAME encoder".into()))?;
    b.set_num_channels(channels)
        .map_err(|e| EncodeError::Lame(e.to_string()))?;
    b.set_sample_rate(spool::SPOOL_RATE)
        .map_err(|e| EncodeError::Lame(e.to_string()))?;
    b.set_brate(brate)
        .map_err(|e| EncodeError::Lame(e.to_string()))?;
    b.set_mode(mode)
        .map_err(|e| EncodeError::Lame(e.to_string()))?;
    b.set_quality(Quality::Good)
        .map_err(|e| EncodeError::Lame(e.to_string()))?;
    b.build().map_err(|e| EncodeError::Lame(e.to_string()))
}

/// Flushes the encoder and patches in the LAME/Info tag so decoders can
/// trim the encoder delay/padding (gapless, exact duration on decode).
fn finish_lame(encoder: &mut LameEncoder, out: &mut Vec<u8>) -> Result<(), EncodeError> {
    out.reserve(7200);
    // This is the end of a standalone file. FlushNoGap only drains the
    // bitstream for a continuing encode and leaves final PCM unencoded.
    // FlushGap encodes that tail and records padding for gapless trimming.
    encoder
        .flush_to_vec::<FlushGap>(out)
        .map_err(|e| EncodeError::Lame(e.to_string()))?;
    let mut tag = Vec::with_capacity(encoder.lame_tag_size().max(1));
    encoder.lame_tag_encode_to_vec(&mut tag).ok_or_else(|| {
        EncodeError::Lame("missing gapless timing tag after finalizing MP3".into())
    })?;
    let at = encoder.id3v2_tag_size();
    let header = out.get_mut(at..at + tag.len()).ok_or_else(|| {
        EncodeError::Lame("gapless timing tag does not fit the MP3 header".into())
    })?;
    header.copy_from_slice(&tag);
    Ok(())
}

/// `me.wav` + `them.wav` -> stereo 64 kbps MP3 bytes at `tmp`, fsynced (and
/// encrypted with `HARKENC1` when `audio_key` is `Some`).
fn encode_stereo_archive(
    me: &Path,
    them: &Path,
    tmp: &Path,
    audio_key: Option<&AudioKey>,
) -> Result<(), EncodeError> {
    let mut encoder = lame_builder(2, Mode::Stereo, Bitrate::Kbps64)?;
    let mut pair = SpoolPairChunks::open_with_key(me, them, audio_key)?;
    let mut buf = Vec::new();
    while let Some((left, right)) = pair.next_chunk()? {
        buf.reserve(mp3lame_encoder::max_required_buffer_size(left.len()));
        encoder
            .encode_to_vec(
                DualPcm {
                    left: &left,
                    right: &right,
                },
                &mut buf,
            )
            .map_err(|e| EncodeError::Lame(e.to_string()))?;
    }
    finish_lame(&mut encoder, &mut buf)?;

    if let Some(key) = audio_key {
        let mut writer = ChunkedEncryptWriter::create(tmp, key, ARCHIVE_CHUNK_SIZE, false)
            .map_err(|e| EncodeError::Verify(e.to_string()))?;
        writer
            .write_plaintext(&buf)
            .map_err(|e| EncodeError::Verify(e.to_string()))?;
        writer
            .finish()
            .map_err(|e| EncodeError::Verify(e.to_string()))?;
    } else {
        let mut file = File::create(tmp)?;
        file.write_all(&buf)?;
        file.sync_all()?;
    }
    Ok(())
}

/// Either a spool pair or an MP3 archive, exposed as the same
/// chunk-at-a-time (left, right) i16 stream so the mono exports do not care
/// which source they are mixing down.
enum MixSource {
    Spools(SpoolPairChunks),
    Archive(ArchiveDecoder),
}

impl MixSource {
    fn open_with_key(
        src: &MeetingAudio,
        audio_key: Option<&AudioKey>,
    ) -> Result<Self, EncodeError> {
        match src {
            MeetingAudio::Spools { me, them } => Ok(Self::Spools(SpoolPairChunks::open_with_key(
                me, them, audio_key,
            )?)),
            MeetingAudio::Archive(path) => Ok(Self::Archive(ArchiveDecoder::open_with_key(
                path, audio_key,
            )?)),
        }
    }

    fn next_chunk(&mut self) -> Result<Option<StereoChunk>, EncodeError> {
        match self {
            Self::Spools(s) => Ok(s.next_chunk()?),
            Self::Archive(a) => a.next_chunk(CHUNK_FRAMES),
        }
    }
}

#[cfg(test)]
mod tests;
