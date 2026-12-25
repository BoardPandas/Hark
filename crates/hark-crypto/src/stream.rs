//! Fixed-stride, seekable, crash-recoverable chunked AES-256-GCM (`HARKENC1`)
//! for meeting audio files on disk.
//!
//! Layout (48-byte header followed by authenticated chunks):
//! - `[0..8]`   `b"HARKENC1"` magic
//! - `[8]`      format version (`1`)
//! - `[9]`      key_id (`1` for primary)
//! - `[10..14]` chunk plaintext size in bytes (`u32` LE; 64 KiB archives, 16 KiB spools)
//! - `[14..16]` reserved (`[0, 0]`)
//! - `[16..24]` plaintext length (`u64` LE; `u64::MAX` while an append-only spool is open)
//! - `[24..48]` per-file 192-bit random salt -> HKDF-SHA512 derives unique 256-bit file key
//!
//! Every full chunk (`0..full_chunks`) encrypts `chunk_size` plaintext bytes
//! with `is_final = 0` (`chunk_size + 16` encoded bytes). Closing appends one
//! final chunk at index `full_chunks` with `0 <= tail_len < chunk_size` and
//! `is_final = 1` (`tail_len + 16` encoded bytes), then patches `plaintext_len`.
//! Fixed chunk stride yields O(1) random-access `Seek` (for Symphonia MP3
//! decoding), constant memory during streaming uploads, exact `Content-Length`,
//! and clean crash recovery on unclosed spools.

use crate::{derive_hkdf_sha512, random_bytes, AudioKey, CryptoError, KEY_LEN};
use aws_lc_rs::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use zeroize::Zeroizing;

pub const MAGIC: [u8; 8] = *b"HARKENC1";
pub const FORMAT_VERSION: u8 = 1;
pub const HEADER_LEN: u64 = 48;
pub const TAG_LEN: usize = 16;
pub const ARCHIVE_CHUNK_SIZE: usize = 64 * 1024;
pub const SPOOL_CHUNK_SIZE: usize = 16 * 1024;
const MIN_CHUNK_SIZE: usize = 1024;
const MAX_CHUNK_SIZE: usize = 16 * 1024 * 1024;
const OPEN_SENTINEL: u64 = u64::MAX;
const SALT_LEN: usize = 24;
const FILE_KEY_INFO: &[u8] = b"hark-audio-file-v1";

#[derive(Clone, Copy, Debug)]
struct Header {
    key_id: u8,
    chunk_size: u32,
    plaintext_len: u64,
    salt: [u8; SALT_LEN],
}

impl Header {
    fn encode(&self) -> [u8; HEADER_LEN as usize] {
        let mut out = [0u8; HEADER_LEN as usize];
        out[0..8].copy_from_slice(&MAGIC);
        out[8] = FORMAT_VERSION;
        out[9] = self.key_id;
        out[10..14].copy_from_slice(&self.chunk_size.to_le_bytes());
        out[14..16].copy_from_slice(&[0, 0]);
        out[16..24].copy_from_slice(&self.plaintext_len.to_le_bytes());
        out[24..48].copy_from_slice(&self.salt);
        out
    }

    fn decode(bytes: &[u8; HEADER_LEN as usize]) -> Result<Self, CryptoError> {
        if bytes[0..8] != MAGIC {
            return Err(CryptoError::InvalidFormat("missing HARKENC1 magic"));
        }
        if bytes[8] != FORMAT_VERSION {
            return Err(CryptoError::InvalidFormat("unsupported HARKENC1 version"));
        }
        let key_id = bytes[9];
        let chunk_size = u32::from_le_bytes(bytes[10..14].try_into().expect("4 bytes"));
        if (chunk_size as usize) < MIN_CHUNK_SIZE || (chunk_size as usize) > MAX_CHUNK_SIZE {
            return Err(CryptoError::InvalidFormat("chunk size out of range"));
        }
        if bytes[14..16] != [0, 0] {
            return Err(CryptoError::InvalidFormat("non-zero reserved header bytes"));
        }
        let plaintext_len = u64::from_le_bytes(bytes[16..24].try_into().expect("8 bytes"));
        let mut salt = [0u8; SALT_LEN];
        salt.copy_from_slice(&bytes[24..48]);
        Ok(Self {
            key_id,
            chunk_size,
            plaintext_len,
            salt,
        })
    }

    fn chunk_stride(&self) -> u64 {
        u64::from(self.chunk_size) + TAG_LEN as u64
    }

    fn expected_closed_file_len(&self) -> Option<u64> {
        if self.plaintext_len == OPEN_SENTINEL {
            return None;
        }
        let cs = u64::from(self.chunk_size);
        let full = self.plaintext_len / cs;
        let tail = self.plaintext_len % cs;
        HEADER_LEN
            .checked_add(full.checked_mul(self.chunk_stride())?)?
            .checked_add(tail)?
            .checked_add(TAG_LEN as u64)
    }
}

fn chunk_nonce(chunk_index: u64, is_final: bool) -> Nonce {
    let mut n = [0u8; 12];
    n[3] = u8::from(is_final);
    n[4..12].copy_from_slice(&chunk_index.to_be_bytes());
    Nonce::assume_unique_for_key(n)
}

fn chunk_aad(header: &Header, chunk_index: u64, is_final: bool, pt_len: u32) -> [u8; 27] {
    let mut aad = [0u8; 27];
    aad[0..8].copy_from_slice(&MAGIC);
    aad[8] = FORMAT_VERSION;
    aad[9] = header.key_id;
    aad[10..14].copy_from_slice(&header.chunk_size.to_le_bytes());
    aad[14..22].copy_from_slice(&chunk_index.to_le_bytes());
    aad[22] = u8::from(is_final);
    aad[23..27].copy_from_slice(&pt_len.to_le_bytes());
    aad
}

fn derive_file_key(
    audio_key_bytes: &[u8; KEY_LEN],
    salt: &[u8; SALT_LEN],
) -> Result<LessSafeKey, CryptoError> {
    let sub: Zeroizing<[u8; KEY_LEN]> = derive_hkdf_sha512(audio_key_bytes, salt, FILE_KEY_INFO)?;
    let unbound = UnboundKey::new(&AES_256_GCM, &*sub).map_err(|_| CryptoError::KeyDerivation)?;
    Ok(LessSafeKey::new(unbound))
}

/// Peek the first 8 bytes of `path` to determine whether it is a `HARKENC1`
/// encrypted stream. Missing files return `Ok(false)`.
pub fn is_encrypted_file(path: &Path) -> io::Result<bool> {
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let mut buf = [0u8; 8];
    match file.read_exact(&mut buf) {
        Ok(()) => Ok(buf == MAGIC),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e),
    }
}

/// Append-only streaming AES-256-GCM writer. Full chunks are encrypted and
/// flushed immediately (`is_final = 0`), bounding crash loss to `< chunk_size`.
pub struct ChunkedEncryptWriter {
    file: File,
    header: Header,
    key: LessSafeKey,
    buf: Vec<u8>,
    chunk_index: u64,
    plaintext_written: u64,
    writable: bool,
}

impl ChunkedEncryptWriter {
    /// Create a new encrypted file at `path` (with `create_new` semantics when
    /// `exclusive` is true, or truncating otherwise).
    pub fn create(
        path: &Path,
        audio_key: &AudioKey,
        chunk_size: usize,
        exclusive: bool,
    ) -> Result<Self, CryptoError> {
        if !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&chunk_size) {
            return Err(CryptoError::InvalidFormat("chunk size out of range"));
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut opts = OpenOptions::new();
        opts.write(true);
        if exclusive {
            opts.create_new(true);
        } else {
            opts.create(true).truncate(true);
        }
        let mut file = opts.open(path)?;
        let salt = random_bytes::<SALT_LEN>()?;
        let header = Header {
            key_id: audio_key.key_id(),
            chunk_size: chunk_size as u32,
            plaintext_len: OPEN_SENTINEL,
            salt,
        };
        let key = derive_file_key(audio_key.primary_bytes(), &salt)?;
        file.write_all(&header.encode())?;
        Ok(Self {
            file,
            header,
            key,
            buf: Vec::with_capacity(chunk_size + TAG_LEN),
            chunk_index: 0,
            plaintext_written: 0,
            writable: true,
        })
    }

    /// Plaintext bytes accepted so far (including bytes still buffered).
    pub fn plaintext_len(&self) -> u64 {
        self.plaintext_written
    }

    /// Append plaintext bytes; every complete `chunk_size` block is immediately
    /// encrypted and written to the underlying file. A failure retires this
    /// writer. Leave the file to `recover_encrypted_file` in that case.
    pub fn write_plaintext(&mut self, mut data: &[u8]) -> Result<(), CryptoError> {
        self.ensure_writable()?;
        let cs = self.header.chunk_size as usize;
        while !data.is_empty() {
            let need = cs - self.buf.len();
            let take = data.len().min(need);
            self.buf.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.buf.len() == cs {
                self.flush_chunk(false)?;
            }
            self.plaintext_written += take as u64;
        }
        Ok(())
    }

    /// Flush the OS file handle without closing the stream.
    pub fn flush(&mut self) -> io::Result<()> {
        self.ensure_writable()?;
        self.file.flush().inspect_err(|_| self.writable = false)
    }

    fn ensure_writable(&self) -> io::Result<()> {
        if !self.writable {
            return Err(io::Error::other(
                "encrypted stream stopped after an earlier error",
            ));
        }
        Ok(())
    }

    /// Seal the final chunk (`is_final = 1`), patch `plaintext_len` in the
    /// header, and `sync_all()` the file.
    pub fn finish(mut self) -> Result<u64, CryptoError> {
        self.finish_in_place()?;
        Ok(self.plaintext_written)
    }

    fn finish_in_place(&mut self) -> Result<(), CryptoError> {
        self.ensure_writable()?;
        self.flush_chunk(true)?;
        patch_length(&mut self.file, self.plaintext_written)?;
        Ok(())
    }

    fn flush_chunk(&mut self, is_final: bool) -> Result<(), CryptoError> {
        // Sealing replaces plaintext in place. After a partial write neither
        // the buffer nor the file cursor is safe to reuse. Only a successful
        // non-final write permits another append or a best-effort Drop.
        self.writable = false;
        let pt_len = self.buf.len() as u32;
        let aad = chunk_aad(&self.header, self.chunk_index, is_final, pt_len);
        self.key
            .seal_in_place_append_tag(
                chunk_nonce(self.chunk_index, is_final),
                Aad::from(&aad),
                &mut self.buf,
            )
            .map_err(|_| CryptoError::Encrypt)?;
        self.file.write_all(&self.buf)?;
        self.buf.clear();
        self.chunk_index += 1;
        self.writable = !is_final;
        Ok(())
    }
}

fn patch_length(file: &mut File, plaintext_len: u64) -> io::Result<()> {
    file.seek(SeekFrom::Start(16))?;
    file.write_all(&plaintext_len.to_le_bytes())?;
    #[cfg(test)]
    io_failures::check(io_failures::Fault::Sync)?;
    file.sync_all()
}

impl Write for ChunkedEncryptWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_plaintext(buf).map_err(|error| match error {
            CryptoError::Io(e) => e,
            other => io::Error::other(other),
        })?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        ChunkedEncryptWriter::flush(self)
    }
}

impl Drop for ChunkedEncryptWriter {
    fn drop(&mut self) {
        if self.writable {
            let _ = self.finish_in_place();
        }
    }
}

/// Random-access, O(1)-seekable decrypting reader over a closed `HARKENC1` file.
pub struct ChunkedDecryptReader {
    file: File,
    header: Header,
    key: LessSafeKey,
    pos: u64,
    cached_chunk: Option<(u64, Vec<u8>)>,
}

impl ChunkedDecryptReader {
    /// Open and authenticate the header + final chunk of a closed `HARKENC1`
    /// file (trying the primary key and any legacy rotation keys).
    pub fn open(path: &Path, audio_key: &AudioKey) -> Result<Self, CryptoError> {
        let mut file = File::open(path)?;
        let file_len = file.metadata()?.len();
        if file_len < HEADER_LEN {
            return Err(CryptoError::InvalidFormat(
                "encrypted file shorter than header",
            ));
        }
        let mut raw_header = [0u8; HEADER_LEN as usize];
        file.read_exact(&mut raw_header)?;
        let header = Header::decode(&raw_header)?;
        let expected_len = header
            .expected_closed_file_len()
            .ok_or(CryptoError::InvalidFormat(
                "encrypted file was not cleanly closed",
            ))?;
        if file_len != expected_len {
            return Err(CryptoError::InvalidFormat("encrypted file length mismatch"));
        }

        let cs = u64::from(header.chunk_size);
        let final_idx = header.plaintext_len / cs;
        let tail_len = (header.plaintext_len % cs) as usize;

        // Authenticate the final chunk right away: validates both the key and
        // the exact plaintext length against truncation or tampering.
        let key = key_for_chunk(&mut file, &header, audio_key, final_idx, true, tail_len)?;
        Ok(Self {
            file,
            header,
            key,
            pos: 0,
            cached_chunk: None,
        })
    }

    /// Exact decrypted byte length of the stream.
    pub fn plaintext_len(&self) -> u64 {
        self.header.plaintext_len
    }

    fn load_chunk(&mut self, chunk_idx: u64) -> io::Result<&[u8]> {
        let hit = self
            .cached_chunk
            .as_ref()
            .is_some_and(|(idx, _)| *idx == chunk_idx);
        if !hit {
            let cs = u64::from(self.header.chunk_size);
            let final_idx = self.header.plaintext_len / cs;
            let is_final = chunk_idx == final_idx;
            let pt_len = if is_final {
                (self.header.plaintext_len % cs) as usize
            } else {
                self.header.chunk_size as usize
            };
            let plain = read_and_open_chunk(
                &mut self.file,
                &self.header,
                &self.key,
                chunk_idx,
                is_final,
                pt_len,
            )
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
            self.cached_chunk = Some((chunk_idx, plain));
        }
        Ok(&self.cached_chunk.as_ref().expect("just populated").1)
    }
}

impl Read for ChunkedDecryptReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.pos >= self.header.plaintext_len {
            return Ok(0);
        }
        let cs = u64::from(self.header.chunk_size);
        let chunk_idx = self.pos / cs;
        let offset = (self.pos % cs) as usize;
        let chunk = self.load_chunk(chunk_idx)?;
        let avail = &chunk[offset..];
        let take = avail.len().min(out.len());
        out[..take].copy_from_slice(&avail[..take]);
        self.pos += take as u64;
        Ok(take)
    }
}

impl Seek for ChunkedDecryptReader {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let target: i128 = match pos {
            SeekFrom::Start(n) => i128::from(n),
            SeekFrom::End(delta) => i128::from(self.header.plaintext_len) + i128::from(delta),
            SeekFrom::Current(delta) => i128::from(self.pos) + i128::from(delta),
        };
        if target < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot seek before start of encrypted stream",
            ));
        }
        self.pos = u64::try_from(target)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "seek position overflow"))?;
        Ok(self.pos)
    }
}

fn key_for_chunk(
    file: &mut File,
    header: &Header,
    audio_key: &AudioKey,
    chunk_idx: u64,
    is_final: bool,
    pt_len: usize,
) -> Result<LessSafeKey, CryptoError> {
    for candidate in audio_key.candidate_keys(header.key_id) {
        let key = derive_file_key(candidate, &header.salt)?;
        match read_and_open_chunk(file, header, &key, chunk_idx, is_final, pt_len) {
            Ok(_) => return Ok(key),
            Err(CryptoError::Decrypt) => continue,
            Err(e) => return Err(e),
        }
    }
    Err(CryptoError::Decrypt)
}

fn read_and_open_chunk(
    file: &mut File,
    header: &Header,
    key: &LessSafeKey,
    chunk_idx: u64,
    is_final: bool,
    pt_len: usize,
) -> Result<Vec<u8>, CryptoError> {
    let offset = HEADER_LEN
        .checked_add(
            chunk_idx
                .checked_mul(header.chunk_stride())
                .ok_or(CryptoError::InvalidFormat("chunk offset overflow"))?,
        )
        .ok_or(CryptoError::InvalidFormat("chunk offset overflow"))?;
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; pt_len + TAG_LEN];
    #[cfg(test)]
    io_failures::check(io_failures::Fault::Read(chunk_idx))?;
    file.read_exact(&mut buf)?;
    let aad = chunk_aad(header, chunk_idx, is_final, pt_len as u32);
    let plain = key
        .open_in_place(chunk_nonce(chunk_idx, is_final), Aad::from(&aad), &mut buf)
        .map_err(|_| CryptoError::Decrypt)?;
    let len = plain.len();
    buf.truncate(len);
    Ok(buf)
}

/// Outcome of crash-recovering an encrypted `HARKENC1` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamRecovery {
    /// File was already cleanly closed; `plaintext_len` is its verified size.
    Intact { plaintext_len: u64 },
    /// File was left open (e.g. crash mid-recording); all complete valid chunks
    /// were kept, any partial tail was truncated, and the final frame + header
    /// were sealed.
    Repaired { plaintext_len: u64 },
}

// A short write at offset 16 leaves a prefix of the intended little-endian
// length followed by the unwritten bytes of OPEN_SENTINEL.
fn partial_length_patch(stored: u64, expected: u64) -> bool {
    let stored = stored.to_le_bytes();
    let expected = expected.to_le_bytes();
    (1..8).any(|n| stored[..n] == expected[..n] && stored[n..].iter().all(|&b| b == 0xff))
}

/// Inspect a `HARKENC1` file after a possible crash. Closed files are verified
/// without modification. Recovery keeps authenticated chunks, including a
/// final chunk written before an interrupted length patch. Read errors leave
/// the entire file untouched for retry.
pub fn recover_encrypted_file(
    path: &Path,
    audio_key: &AudioKey,
) -> Result<StreamRecovery, CryptoError> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let file_len = file.metadata()?.len();
    if file_len < HEADER_LEN {
        return Err(CryptoError::InvalidFormat(
            "encrypted file shorter than header",
        ));
    }
    let mut raw_header = [0u8; HEADER_LEN as usize];
    file.read_exact(&mut raw_header)?;
    let header = Header::decode(&raw_header)?;
    let stride = header.chunk_stride();
    let max_chunks = (file_len - HEADER_LEN) / stride;
    let cs = u64::from(header.chunk_size);
    let tail = ((file_len - HEADER_LEN) % stride).checked_sub(TAG_LEN as u64);
    let open = header.plaintext_len == OPEN_SENTINEL;
    if !open
        && !tail.is_some_and(|n| partial_length_patch(header.plaintext_len, max_chunks * cs + n))
    {
        drop(file);
        let reader = ChunkedDecryptReader::open(path, audio_key)?;
        return Ok(StreamRecovery::Intact {
            plaintext_len: reader.plaintext_len(),
        });
    }

    let key = match (max_chunks, tail) {
        // The final chunk could be the entire recording. Without a verified
        // prefix we cannot distinguish a torn first chunk from a wrong key.
        (0, Some(n)) => {
            key_for_chunk(&mut file, &header, audio_key, 0, true, n as usize)?;
            patch_length(&mut file, n)?;
            return Ok(StreamRecovery::Repaired { plaintext_len: n });
        }
        (0, None) => derive_file_key(audio_key.primary_bytes(), &header.salt)?,
        _ => key_for_chunk(&mut file, &header, audio_key, 0, false, cs as usize)?,
    };

    // Chunk 0 already selected the key. Only an authentication failure in an
    // open stream can establish a damaged tail. A failed seek/read proves
    // nothing about the bytes on disk, even if read_exact saw UnexpectedEof.
    let mut valid_chunks = max_chunks;
    for idx in 1..max_chunks {
        match read_and_open_chunk(&mut file, &header, &key, idx, false, cs as usize) {
            Ok(_) => {}
            Err(CryptoError::Decrypt) if open => {
                valid_chunks = idx;
                break;
            }
            Err(e) => return Err(e),
        }
    }

    if let Some(n) = tail.filter(|_| valid_chunks == max_chunks) {
        match read_and_open_chunk(&mut file, &header, &key, max_chunks, true, n as usize) {
            Ok(_) => {
                let plaintext_len = max_chunks * cs + n;
                patch_length(&mut file, plaintext_len)?;
                return Ok(StreamRecovery::Repaired { plaintext_len });
            }
            Err(CryptoError::Decrypt) if open => {}
            Err(e) => return Err(e),
        }
    }

    // Append empty final frame (is_final = 1) at index `valid_chunks`.
    let mut empty = Vec::with_capacity(TAG_LEN);
    let aad = chunk_aad(&header, valid_chunks, true, 0);
    key.seal_in_place_append_tag(chunk_nonce(valid_chunks, true), Aad::from(&aad), &mut empty)
        .map_err(|_| CryptoError::Encrypt)?;
    let valid_end = HEADER_LEN + valid_chunks * stride;
    file.seek(SeekFrom::Start(valid_end))?;
    file.set_len(valid_end)?;
    file.write_all(&empty)?;

    let plaintext_len = valid_chunks * cs;
    patch_length(&mut file, plaintext_len)?;
    Ok(StreamRecovery::Repaired { plaintext_len })
}

/// Atomically encrypt an existing plaintext file in place via a sibling
/// `.enc.tmp` file. No-op (`Ok(false)`) if the file is already `HARKENC1`.
pub fn encrypt_file_in_place(
    path: &Path,
    audio_key: &AudioKey,
    chunk_size: usize,
) -> Result<bool, CryptoError> {
    if is_encrypted_file(path)? {
        return Ok(false);
    }
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".enc.tmp");
    let tmp = path.with_file_name(tmp_name);

    let result = (|| -> Result<(), CryptoError> {
        let mut src = File::open(path)?;
        let expected_len = src.metadata()?.len();
        let mut writer = ChunkedEncryptWriter::create(&tmp, audio_key, chunk_size, false)?;
        let mut buf = vec![0u8; chunk_size];
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            writer.write_plaintext(&buf[..n])?;
        }
        let written = writer.finish()?;
        if written != expected_len {
            return Err(CryptoError::InvalidFormat(
                "plaintext size changed during migration",
            ));
        }
        let verify = ChunkedDecryptReader::open(&tmp, audio_key)?;
        if verify.plaintext_len() != expected_len {
            return Err(CryptoError::InvalidFormat("encrypted length mismatch"));
        }
        drop(verify);
        drop(src);
        std::fs::rename(&tmp, path)?;
        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result?;
    Ok(true)
}

#[cfg(test)]
mod io_failures;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MasterKey;

    fn key() -> AudioKey {
        MasterKey::generate().unwrap().audio_key(1).unwrap()
    }

    #[test]
    fn round_trip_seek_and_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let k = key();
        for &len in &[0usize, 1, 1023, 1024, 1025, 16_384, 16_385, 40_000] {
            let path = dir.path().join(format!("blob-{len}.bin"));
            let data: Vec<u8> = (0..len)
                .map(|i| (i.wrapping_mul(31) & 0xff) as u8)
                .collect();
            let mut w = ChunkedEncryptWriter::create(&path, &k, 1024, true).unwrap();
            for part in data.chunks(137) {
                w.write_plaintext(part).unwrap();
            }
            assert_eq!(w.finish().unwrap(), len as u64);
            assert!(is_encrypted_file(&path).unwrap());

            let mut r = ChunkedDecryptReader::open(&path, &k).unwrap();
            assert_eq!(r.plaintext_len(), len as u64);
            let mut out = Vec::new();
            r.read_to_end(&mut out).unwrap();
            assert_eq!(out, data);

            if len > 200 {
                r.seek(SeekFrom::Start(150)).unwrap();
                let mut slice = [0u8; 50];
                r.read_exact(&mut slice).unwrap();
                assert_eq!(&slice[..], &data[150..200]);

                r.seek(SeekFrom::End(-32)).unwrap();
                let mut tail = [0u8; 32];
                r.read_exact(&mut tail).unwrap();
                assert_eq!(&tail[..], &data[len - 32..]);
            }
        }
    }

    #[test]
    fn tampering_truncation_and_wrong_key_fail() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audio.mp3");
        let k1 = key();
        let k2 = key();
        let mut w = ChunkedEncryptWriter::create(&path, &k1, 1024, true).unwrap();
        w.write_plaintext(&vec![0xAB; 2500]).unwrap();
        w.finish().unwrap();

        assert!(ChunkedDecryptReader::open(&path, &k2).is_err());

        // Flip a byte inside chunk 0 ciphertext; reading chunk 0 must fail.
        let mut bytes = std::fs::read(&path).unwrap();
        let bad = dir.path().join("flipped.mp3");
        bytes[HEADER_LEN as usize + 10] ^= 0x80;
        std::fs::write(&bad, &bytes).unwrap();
        let mut r = ChunkedDecryptReader::open(&bad, &k1).unwrap();
        let mut out = Vec::new();
        assert!(r.read_to_end(&mut out).is_err());

        // Truncate 1 byte off the end; open must reject immediately.
        let orig = std::fs::read(&path).unwrap();
        let trunc = dir.path().join("trunc.mp3");
        std::fs::write(&trunc, &orig[..orig.len() - 1]).unwrap();
        assert!(ChunkedDecryptReader::open(&trunc, &k1).is_err());
    }

    #[test]
    fn unclosed_spool_with_torn_tail_recovers_all_complete_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("me.wav");
        let k = key();

        // Simulate a crash after two full chunks and 100 bytes of a torn third chunk.
        let data: Vec<u8> = (0..2048).map(|i| (i & 0xff) as u8).collect();
        let mut w = ChunkedEncryptWriter::create(&path, &k, 1024, true).unwrap();
        w.write_plaintext(&data).unwrap();
        w.flush().unwrap();
        // Prevent Drop from sealing (simulating SIGKILL).
        std::mem::forget(w);

        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(&[0x55; 100]).unwrap();
        drop(f);

        assert!(ChunkedDecryptReader::open(&path, &k).is_err());
        let rec = recover_encrypted_file(&path, &k).unwrap();
        assert_eq!(
            rec,
            StreamRecovery::Repaired {
                plaintext_len: 2048
            }
        );

        let mut r = ChunkedDecryptReader::open(&path, &k).unwrap();
        let mut out = Vec::new();
        r.read_to_end(&mut out).unwrap();
        assert_eq!(out, data);
    }

    #[test]
    fn encrypt_file_in_place_migrates_plaintext_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.mp3");
        let secret = b"TOP_SECRET_MEETING_AUDIO_SENTINEL_12345".repeat(200);
        std::fs::write(&path, &secret).unwrap();

        let k = key();
        assert!(encrypt_file_in_place(&path, &k, 4096).unwrap());
        assert!(!encrypt_file_in_place(&path, &k, 4096).unwrap());

        let on_disk = std::fs::read(&path).unwrap();
        assert!(
            !on_disk.windows(32).any(|w| w == &secret[..32]),
            "plaintext must not remain on disk"
        );

        let mut r = ChunkedDecryptReader::open(&path, &k).unwrap();
        let mut decrypted = Vec::new();
        r.read_to_end(&mut decrypted).unwrap();
        assert_eq!(decrypted, secret);
    }
}
