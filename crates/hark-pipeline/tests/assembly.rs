//! Window-assembly integration against a synthetic ring buffer fed with the
//! committed spike fixture. Real speech must pass the gate and preserve
//! the full window length at 16 kHz.

use hark_audio::ring::ring;
use hark_audio::{assemble_window, window, Assembled, WindowParams};

#[test]
fn fixture_speech_survives_window_assembly() {
    let speech = hark_stt::wav::parse_wav_16k_mono(hark_stt::fixture::SPIKE_WAV)
        .expect("fixture parses")
        .samples;
    let rate = 16_000_u32;
    let p = WindowParams::default();

    // Build a synthetic capture: 1 s of silence, the fixture speech (as if
    // spoken during the hold), then enough silence for the tail.
    let (producer, consumer) = ring(window::ring_capacity(rate, &p));
    let lead_in = vec![0.0_f32; rate as usize];
    let tail_pad = vec![0.0_f32; rate as usize];
    producer.push(&lead_in);
    let down_abs = consumer.total_written();
    producer.push(&speech);
    let up_abs = consumer.total_written();
    producer.push(&tail_pad);

    let clip =
        match assemble_window(&consumer, rate, down_abs, up_abs, &p).expect("assembly succeeds") {
            Assembled::Clip(c) => c,
            Assembled::Gated(v) => panic!("real speech must pass the silence gate, got {v:?}"),
        };

    // At the 16 kHz source rate resampling is a passthrough, so the clip is
    // exactly pre-roll + hold + tail samples.
    let expected = window::ms_to_samples(p.preroll_ms, rate)
        + speech.len() as u64
        + window::ms_to_samples(p.tail_ms, rate);
    assert_eq!(clip.samples_16k.len() as u64, expected);
}
