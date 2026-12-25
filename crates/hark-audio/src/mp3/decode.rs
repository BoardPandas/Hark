//! The decode side: a saved meeting MP3 as bounded (left, right) i16 chunks.

use hark_crypto::stream::ChunkedDecryptReader;
use hark_crypto::AudioKey;
use std::io::{Read, Seek, SeekFrom};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;

use super::*;

pub(super) enum AudioFile {
    Plain(File, u64),
    Encrypted(ChunkedDecryptReader),
}

impl AudioFile {
    pub(super) fn open(path: &Path, audio_key: Option<&AudioKey>) -> io::Result<Self> {
        if let Some(reader) = spool::open_encrypted(path, audio_key)? {
            Ok(Self::Encrypted(reader))
        } else {
            let file = File::open(path)?;
            let len = file.metadata()?.len();
            Ok(Self::Plain(file, len))
        }
    }

    pub(super) fn len(&self) -> u64 {
        match self {
            Self::Plain(_, len) => *len,
            Self::Encrypted(r) => r.plaintext_len(),
        }
    }
}

impl Read for AudioFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(f, _) => f.read(buf),
            Self::Encrypted(r) => r.read(buf),
        }
    }
}

impl Seek for AudioFile {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        match self {
            Self::Plain(f, _) => f.seek(pos),
            Self::Encrypted(r) => r.seek(pos),
        }
    }
}

impl MediaSource for AudioFile {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.len())
    }
}

// Recovery must distinguish a failed read from invalid MP3 contents.
impl From<SymphoniaError> for EncodeError {
    fn from(error: SymphoniaError) -> Self {
        match error {
            SymphoniaError::IoError(e) if e.kind() != io::ErrorKind::UnexpectedEof => Self::Io(e),
            e => Self::Decode(e.to_string()),
        }
    }
}

/// Decodes an MP3 archive to (left, right) i16 chunks. Mono files (should
/// not occur for our own archives, but a defensive read) duplicate channel 0
/// into both sides.
pub(super) struct ArchiveDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    /// Decoded-but-not-yet-yielded samples, drained by `next_chunk`.
    pending_l: Vec<i16>,
    pending_r: Vec<i16>,
    finished: bool,
}

impl ArchiveDecoder {
    #[cfg(test)]
    pub(super) fn open(path: &Path) -> Result<Self, EncodeError> {
        Self::open_with_key(path, None)
    }

    pub(super) fn open_with_key(
        path: &Path,
        audio_key: Option<&AudioKey>,
    ) -> Result<Self, EncodeError> {
        let source = Box::new(AudioFile::open(path, audio_key)?);
        let mss = MediaSourceStream::new(source, Default::default());
        let mut hint = Hint::new();
        hint.with_extension("mp3");
        let format = symphonia::default::get_probe().probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or_else(|| EncodeError::Decode("no default audio track".into()))?;
        let track_id = track.id;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or_else(|| EncodeError::Decode("no audio codec parameters".into()))?;
        if params.sample_rate != Some(spool::SPOOL_RATE) {
            return Err(EncodeError::Decode(
                "meeting archives must use 16 kHz audio".into(),
            ));
        }
        if params
            .channels
            .as_ref()
            .is_none_or(|channels| !matches!(channels.count(), 1 | 2))
        {
            return Err(EncodeError::Decode(
                "meeting archives must have one or two channels".into(),
            ));
        }
        // Gapless trimming (the LAME/Info tag's encoder delay and padding) is
        // a decoder option since symphonia 0.6, on by default; the duration
        // check in verify depends on it.
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default().gapless(true))?;
        Ok(Self {
            format,
            decoder,
            track_id,
            pending_l: Vec::new(),
            pending_r: Vec::new(),
            finished: false,
        })
    }

    /// Up to `want` (left, right) samples, or `None` once every decoded
    /// frame has been yielded. Draining each chunk bounds the pending
    /// samples to one requested chunk plus at most one decoded packet.
    pub(super) fn next_chunk(&mut self, want: usize) -> Result<Option<StereoChunk>, EncodeError> {
        self.read_chunk(want, false)
    }

    fn read_chunk(
        &mut self,
        want: usize,
        require_stereo: bool,
    ) -> Result<Option<StereoChunk>, EncodeError> {
        while !self.finished && self.pending_l.len() < want {
            match self.format.next_packet() {
                Ok(Some(packet)) => {
                    if packet.track_id != self.track_id {
                        continue;
                    }
                    let decoded = self.decoder.decode(&packet)?;
                    let chans = decoded.spec().channels().count().max(1);
                    if require_stereo && chans != 2 {
                        return Err(EncodeError::Verify("meeting archive must be stereo".into()));
                    }
                    let mut samples = Vec::<f32>::new();
                    decoded.copy_to_vec_interleaved(&mut samples);
                    for frame in samples.chunks_exact(chans) {
                        self.pending_l.push(spool::f32_to_i16(frame[0]));
                        self.pending_r.push(spool::f32_to_i16(frame[chans - 1]));
                    }
                }
                Ok(None) => self.finished = true,
                // A file cut off mid-frame still yields the audio decoded so far.
                Err(SymphoniaError::IoError(e)) if e.kind() == io::ErrorKind::UnexpectedEof => {
                    self.finished = true;
                }
                Err(e) => return Err(e.into()),
            }
        }
        if self.pending_l.is_empty() {
            return Ok(None);
        }
        let take = self.pending_l.len().min(want.max(1));
        let l: Vec<i16> = self.pending_l.drain(..take).collect();
        let r: Vec<i16> = self.pending_r.drain(..take).collect();
        Ok(Some((l, r)))
    }

    /// Playback can salvage a cut-off MP3. Verification must also reach
    /// the length declared by a LAME tag. Untagged legacy files only have
    /// a bitrate estimate, so keep using the actual decode count for those.
    pub(super) fn verified_frames(mut self, require_stereo: bool) -> Result<u64, EncodeError> {
        let declared = self
            .format
            .default_track(TrackType::Audio)
            .filter(|t| t.delay.is_some() && t.padding.is_some())
            .and_then(|t| t.num_frames);
        let mut frames = 0;
        while let Some((left, _)) = self.read_chunk(CHUNK_FRAMES, require_stereo)? {
            frames += left.len() as u64;
        }
        if require_stereo && frames == 0 {
            return Err(EncodeError::Verify("empty meeting archive".into()));
        }
        if declared.is_some_and(|n| frames < n) {
            return Err(EncodeError::Verify("incomplete tagged MP3".into()));
        }
        Ok(frames)
    }

    /// Decodes everything to completion, returning the (left, right) channels
    /// in full. Test-only: production code stays chunked.
    #[cfg(test)]
    pub(super) fn decode_all(mut self) -> Result<(Vec<i16>, Vec<i16>), EncodeError> {
        let (mut l, mut r) = (Vec::new(), Vec::new());
        while let Some((cl, cr)) = self.next_chunk(CHUNK_FRAMES)? {
            l.extend(cl);
            r.extend(cr);
        }
        Ok((l, r))
    }
}
