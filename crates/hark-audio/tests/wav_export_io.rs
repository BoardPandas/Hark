//! What a WAV export asks of the OS, measured on real files. Linux only: it
//! reads this thread's write count and sets a file-size limit. One test, since
//! that limit covers the whole process.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

use hark_audio::mp3::{export_excerpt_wav, export_mono_wav};
use hark_audio::{meeting_audio, spool, MeetingAudio};
use std::path::Path;

const SECONDS: usize = 30;

fn write_calls() -> u64 {
    std::fs::read_to_string("/proc/thread-self/io")
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("syscw: "))
        .unwrap()
        .parse()
        .unwrap()
}

/// Run `job` with files capped at `bytes`; writes past that fail like a full
/// disk (EFBIG, once the signal that comes with it is ignored).
fn with_file_limit<T>(bytes: u64, job: impl FnOnce() -> T) -> T {
    let mut old = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: plain syscalls on a local struct; only the soft limit changes.
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
        assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut old), 0);
        let new = libc::rlimit {
            rlim_cur: bytes,
            ..old
        };
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &new), 0);
    }
    let result = job();
    // SAFETY: restores the limit read above.
    unsafe {
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &old), 0);
    }
    result
}

#[test]
fn wav_exports_write_in_blocks_and_a_full_disk_never_replaces_a_saved_file() {
    let dir = tempfile::tempdir().unwrap();
    let samples: Vec<i16> = (0..SECONDS * spool::SPOOL_RATE as usize)
        .map(|i| (i % 20_000) as i16)
        .collect();
    for name in [spool::ME_FILE, spool::THEM_FILE] {
        let mut writer = spool::SpoolWriter::create(&dir.path().join(name)).unwrap();
        writer.append(&samples).unwrap();
        writer.close().unwrap();
    }
    let source = meeting_audio(dir.path()).unwrap();
    let out_dir = dir.path().join("out");
    std::fs::create_dir(&out_dir).unwrap();
    let out = out_dir.join("share.wav");
    let full = |src: &MeetingAudio, out: &Path| export_mono_wav(src, out).map(|()| 0u64);
    let excerpt =
        |src: &MeetingAudio, out: &Path| export_excerpt_wav(src, out, 0, SECONDS as u64 * 1000);
    type Export<'a> = &'a dyn Fn(&MeetingAudio, &Path) -> Result<u64, hark_audio::EncodeError>;

    let total = 44 + samples.len() as u64 * 2;
    for (name, export) in [("full", &full as Export), ("excerpt", &excerpt)] {
        let before = write_calls();
        export(&source, &out).unwrap();
        let calls = write_calls() - before;
        assert!(calls < 100, "{name}: {calls} writes for {total} bytes");
        assert_eq!(out.metadata().unwrap().len(), total);

        std::fs::write(&out, b"previous export").unwrap();
        // No room at all, full midway, full only at the final flush.
        for limit in [0, total / 2, total - 1] {
            let result = with_file_limit(limit, || export(&source, &out));
            assert!(result.is_err(), "{name}: limit {limit} of {total}");
            assert_eq!(std::fs::read(&out).unwrap(), b"previous export");
            assert_eq!(std::fs::read_dir(&out_dir).unwrap().count(), 1);
        }
    }
}
