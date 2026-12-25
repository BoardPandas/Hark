//! PipeWire system-audio loopback for meeting mode, the Linux "Them" channel.
//! Glue verifiable only against a live session manager; exercised by hand
//! with `examples/loopback_smoke.rs`. Its header describes a private
//! `PIPEWIRE_RUNTIME_DIR` stack with a null sink for headless checks.
//! Discovery-failure tests use private socket peers without an audio server.
//!
//! One dedicated thread owns the entire `pipewire-rs` stack (loop, context,
//! core, registry, streams); every callback runs on it, mirroring the Windows
//! thread that owns its MTA apartment. Timestamped packets are mixed on this
//! thread into one bounded 16 kHz timeline. `pw::init` is process-wide and never
//! balanced with `deinit`: the detection probe and watcher in `hark-meeting`
//! keep the library initialized for the process lifetime anyway.
//!
//! Targeting, measured on PipeWire 1.6 + WirePlumber (2026-09-29):
//! - **ExcludeTree** captures the *monitor of the default sink*. Hark renders
//!   no audio, so "everything but Hark" is simply everything. A targetless
//!   `stream.capture.sink` capture errors out ("no target node available"),
//!   so the default sink's node name is resolved from the
//!   `default.audio.sink` metadata and passed as `target.object`; when that
//!   metadata changes mid-meeting the substream is rebuilt, counting one
//!   discontinuity for the gap.
//! - **IncludeTree** captures the meeting app's *output stream nodes*
//!   directly: a plain capture (no `stream.capture.sink`) with
//!   `target.object` set to the stream node's `object.serial` links to
//!   exactly that node — verified by tapping a stream routed to a
//!   non-default sink while another played into the default one. Nodes are
//!   matched by `/proc` ancestry to the root PID, and nodes that appear
//!   mid-meeting are attached as they show up. If the tree has no output
//!   node when enumeration completes, the capture falls back to the default
//!   sink, the same shape as the coordinator's Windows fallback, and says so
//!   in the log. After an app tap starts, gaps wait for another node in
//!   that same process tree without widening capture to the whole sink.
//!
//! The capture format is fixed in the EnumFormat POD at F32/16 kHz/mono;
//! PipeWire inserts an audioconvert adapter (the counterpart of Windows'
//! `AUTOCONVERTPCM`). The mixer supplies silence while all taps are paused
//! or absent, so the sample count stays the timeline.

use super::{LoopbackError, LoopbackHandle, LoopbackTarget, LOOPBACK_RATE};
use crate::ring::{ring, Consumer, Producer};
use pipewire as pw;
use pw::properties::properties;
use pw::spa::pod::Pod;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

#[path = "linux_mix.rs"]
mod mix;
use mix::{Mixer, PacketClock};
#[path = "linux_route.rs"]
mod route;
use route::{Routing, Source};

/// The loop timer's period: bounds shutdown latency and paces substream
/// bookkeeping. Same shape as the Windows thread's 100 ms wait timeout.
const TICK: Duration = Duration::from_millis(100);

/// Samples converted per `Mixer::push` batch, small enough for the stack.
const PUSH_BATCH: usize = 480;

/// State shared with the handle, all atomics: the capture thread never holds
/// a lock the app side could contend on.
#[derive(Clone, Default)]
struct Shared {
    shutdown: Arc<AtomicBool>,
    stream_error: Arc<AtomicBool>,
    discontinuities: Arc<AtomicU64>,
    start_ns: Arc<AtomicU64>,
    captured_frames: Arc<AtomicU64>,
}

/// Fields drop in declaration order. A PipeWire listener unregisters a
/// native hook and must do so before its stream or proxy is destroyed.
struct Registration<L, O> {
    _listener: L,
    _owner: O,
}

type Substream = Registration<pw::stream::StreamListener<()>, pw::stream::StreamRc>;
type Binding = Registration<Box<dyn pw::proxy::Listener>, Box<dyn pw::proxy::ProxyT>>;

/// Callbacks and `tick` share this state on one thread. Keep borrows short
/// because callbacks fired inside `open_substream` can re-enter it.
struct Thread {
    core: pw::core::CoreRc,
    mixer: Rc<RefCell<Mixer>>,
    shared: Shared,
    /// Live substreams by key (`stream:<serial>` / `monitor:default`), with
    /// their registered listeners: a dropped listener unregisters its
    /// callbacks, so the two live and die together.
    substreams: HashMap<String, Substream>,
    route: Routing,
    /// Previously streaming taps and negotiated, temporarily idle app taps.
    linked: HashSet<String>,
    /// Any substream reached Streaming at least once.
    ever_streamed: bool,
    /// True once start() has been satisfied: the quit conditions then shift
    /// from "live or failed" to "shutdown or failed".
    running: bool,
    /// Set when capture can no longer continue.
    fatal: Option<String>,
    /// When this capture started, bounding the start phase: a stream that
    /// never links must not hang the meeting (the recorder waits on us).
    started: Instant,
    /// A failed tap may be replaced. Bound attempts to link a live target.
    recovering: Option<Instant>,
}

/// How long the start phase may take before giving up, mirroring the Windows
/// activation timeout's role.
const START_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) fn start(
    target: LoopbackTarget,
    ring_seconds: u32,
) -> Result<(LoopbackHandle, Consumer), LoopbackError> {
    let shared = Shared::default();
    let handle = shared.clone();
    let (producer, consumer) = ring(ring_seconds as usize * LOOPBACK_RATE as usize);
    let (result_tx, result_rx) = mpsc::sync_channel::<Result<(), LoopbackError>>(1);
    let thread = std::thread::Builder::new()
        .name("hark-audio-loopback".to_string())
        .spawn(move || capture_thread(target, producer, shared, result_tx))
        .map_err(|e| LoopbackError::Start(format!("spawning the capture thread: {e}")))?;

    match result_rx.recv() {
        Ok(Ok(())) => Ok((
            LoopbackHandle {
                shutdown: handle.shutdown,
                stream_error: handle.stream_error,
                discontinuities: handle.discontinuities,
                start_qpc_ns: handle.start_ns,
                captured_frames: handle.captured_frames,
                thread: Some(thread),
            },
            consumer,
        )),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => Err(LoopbackError::ThreadDied),
    }
}

/// Context properties identifying every Hark stream to the rest of the graph
/// (pavucontrol shows them; the detection probe skips them by pid).
fn context_props() -> pw::properties::PropertiesBox {
    let mut props = properties! {
        *pw::keys::APP_NAME => "Hark",
        "application.process.id" => std::process::id().to_string(),
    };
    if let Some(name) = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().and_then(|n| n.to_str().map(str::to_string)))
    {
        props.insert(*pw::keys::APP_PROCESS_BINARY, name);
    }
    props
}

fn capture_thread(
    target: LoopbackTarget,
    producer: Producer,
    shared: Shared,
    result_tx: mpsc::SyncSender<Result<(), LoopbackError>>,
) {
    if let Err(error) = capture(target, producer, shared, &result_tx) {
        let _ = result_tx.send(Err(error));
    }
}

/// Return errors only during startup. After sending `Ok(())`, report any
/// runtime failure through `stream_error` on the live handle.
fn capture(
    target: LoopbackTarget,
    producer: Producer,
    shared: Shared,
    result_tx: &mpsc::SyncSender<Result<(), LoopbackError>>,
) -> Result<(), LoopbackError> {
    pw::init();
    let failed = |what: &str, e: pw::Error| LoopbackError::Start(format!("{what}: {e}"));
    let mainloop = pw::main_loop::MainLoopRc::new(None)
        .map_err(|e| failed("cannot create the PipeWire loop", e))?;
    let context = pw::context::ContextRc::new(&mainloop, Some(context_props()))
        .map_err(|e| failed("cannot create the PipeWire context", e))?;
    // An SSH session without a desktop may have no PipeWire daemon.
    // The recorder keeps the microphone and the caller shows its notice.
    let core = context
        .connect_rc(None)
        .map_err(|e| failed("cannot connect to PipeWire", e))?;

    let state = Rc::new(RefCell::new(Thread::new(
        core.clone(),
        &target,
        producer,
        shared,
    )));

    // Registry (nodes + sinks) and metadata (the default sink) listeners.
    // Their registrations outlive the enumeration below: they stay in this
    // scope until the thread ends.
    let registry = core
        .get_registry_rc()
        .map_err(|e| failed("cannot get the PipeWire registry", e))?;
    let registry_weak = registry.downgrade();
    let held = Rc::new(RefCell::new(HashMap::new()));

    let reg_state = state.clone();
    let held_objects = held.clone();
    let removed_state = state.clone();
    let _reg_l = registry
        .add_listener_local()
        .global(move |obj| {
            let Some(reg) = registry_weak.upgrade() else {
                return;
            };
            let props = obj.props.as_ref();
            let get = |k: &str| props.and_then(|p| p.get(k)).unwrap_or("").to_string();
            match obj.type_ {
                pw::types::ObjectType::Node => {
                    let class = get("media.class");
                    let serial = get("object.serial");
                    if class == "Audio/Sink" && !get("node.name").is_empty() {
                        reg_state
                            .borrow_mut()
                            .route
                            .add_sink(obj.id, get("node.name"));
                        return;
                    }
                    if class == "Stream/Output/Audio"
                        && !serial.is_empty()
                        && reg_state.borrow().route.per_app()
                    {
                        // Registry globals filter `application.*`, so the
                        // owning pid only shows up in the bound node's info
                        // props — bind and decide there (Include mode only;
                        // Exclude never targets app nodes).
                        if let Ok(node) = reg.bind::<pw::node::Node, _>(obj) {
                            let node_state = reg_state.clone();
                            let id = obj.id;
                            let l = node
                                .add_listener_local()
                                .info(move |info| {
                                    let props = info.props();
                                    let pid = props
                                        .and_then(|p| p.get("application.process.id"))
                                        .and_then(|v| v.parse::<u32>().ok());
                                    if let Some(pid) = pid {
                                        node_state.borrow_mut().route.app_node(id, &serial, pid);
                                    }
                                })
                                .register();
                            held_objects.borrow_mut().insert(
                                id,
                                Binding {
                                    _listener: Box::new(l),
                                    _owner: Box::new(node),
                                },
                            );
                        }
                    }
                }
                pw::types::ObjectType::Metadata => {
                    let Ok(m) = reg.bind::<pw::metadata::Metadata, _>(obj) else {
                        return;
                    };
                    let meta_state = reg_state.clone();
                    let l = m
                        .add_listener_local()
                        .property(move |_subject, key, _t, value| {
                            if key != Some("default.audio.sink") {
                                return 0;
                            }
                            meta_state.borrow_mut().route.set_default_sink(value);
                            0
                        })
                        .register();
                    held_objects.borrow_mut().insert(
                        obj.id,
                        Binding {
                            _listener: Box::new(l),
                            _owner: Box::new(m),
                        },
                    );
                }
                _ => {}
            }
        })
        .global_remove(move |id| {
            removed_state.borrow_mut().route.remove(id);
            let removed = held.borrow_mut().remove(&id);
            drop(removed);
        })
        .register();

    // Two roundtrips: the first drains the registry enumeration, the second
    // flushes the metadata property events the binds above queued (measured:
    // one roundtrip is not enough for those).
    for _ in 0..2 {
        roundtrip(&mainloop, &core, Duration::from_secs(1))
            .map_err(|e| LoopbackError::Start(e.to_string()))?;
    }
    let _connection = watch_connection(&mainloop, &core, state.clone());

    let quit = mainloop.clone();
    let tick_state = state.clone();
    let timer = mainloop.loop_().add_timer(move |_| {
        if tick(&tick_state) {
            quit.quit();
        }
    });
    timer
        .update_timer(Some(TICK), Some(TICK))
        .into_result()
        .map_err(|_| LoopbackError::Start("cannot arm the PipeWire capture timer".into()))?;

    // Phase 1: run until a substream streams, or start fails.
    mainloop.run();
    {
        let mut s = state.borrow_mut();
        if let Some(detail) = s.fatal.take() {
            return Err(LoopbackError::Start(detail));
        }
        if !s.ever_streamed {
            return Err(LoopbackError::Start(
                "shut down before any audio streamed".into(),
            ));
        }
        s.running = true;
    }
    log::info!("loopback open: {target:?}, {LOOPBACK_RATE} Hz mono f32 (PipeWire)");
    let _ = result_tx.send(Ok(()));

    // Phase 2: run until shutdown or a fatal stream error.
    mainloop.run();
    state.borrow_mut().finish();
    Ok(())
}

/// Discovery's listeners expire after each roundtrip. A dead core cannot
/// rebuild any tap, so stop either phase and let the recorder report loss.
fn watch_connection(
    mainloop: &pw::main_loop::MainLoopRc,
    core: &pw::core::CoreRc,
    state: Rc<RefCell<Thread>>,
) -> pw::core::Listener {
    let quit = mainloop.clone();
    core.add_listener_local()
        .error(move |id, _seq, code, _message| {
            if id == pw::core::PW_ID_CORE {
                state.borrow_mut().fatal = Some(format!("PipeWire connection failed ({code})"));
                quit.quit();
            }
        })
        .register()
}

/// Run one bounded PipeWire discovery pass for loopback or microphone detection.
pub fn roundtrip(
    mainloop: &pw::main_loop::MainLoopRc,
    core: &pw::core::CoreRc,
    timeout: Duration,
) -> std::io::Result<()> {
    use std::io;

    let pending = core
        .sync(0)
        .map_err(|_| io::Error::other("cannot request PipeWire discovery"))?;
    let outcome = Rc::new(RefCell::new(None));
    let done = outcome.clone();
    let ml = mainloop.clone();
    let failed = outcome.clone();
    let error_loop = mainloop.clone();
    let _l = core
        .add_listener_local()
        .done(move |id, seq| {
            if id == pw::core::PW_ID_CORE && seq == pending {
                done.borrow_mut().get_or_insert(Ok(()));
                ml.quit();
            }
        })
        .error(move |id, _seq, code, _message| {
            if id == pw::core::PW_ID_CORE {
                *failed.borrow_mut() = Some(Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    format!("PipeWire discovery connection failed ({code})"),
                )));
                error_loop.quit();
            }
        })
        .register();
    // A peer disconnect does not stop the loop. Each discovery pass needs
    // its own timeout because the stream startup timer starts later.
    let expired = outcome.clone();
    let timeout_loop = mainloop.clone();
    let timer = mainloop.loop_().add_timer(move |_| {
        expired.borrow_mut().get_or_insert_with(|| {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "PipeWire discovery timed out",
            ))
        });
        timeout_loop.quit();
    });
    timer
        .update_timer(Some(timeout), None)
        .into_result()
        .map_err(|_| io::Error::other("cannot arm PipeWire discovery timeout"))?;
    mainloop.run();
    let result = outcome
        .borrow_mut()
        .take()
        .unwrap_or_else(|| Err(io::Error::other("PipeWire discovery interrupted")));
    result
}

/// The periodic bookkeeping pass. Returns true when the loop should stop.
/// Every access is a short borrow: `open_substream` re-enters the state from
/// its own callbacks' `Rc`, and a held borrow here would panic there.
fn tick(state: &Rc<RefCell<Thread>>) -> bool {
    if state.borrow().shared.shutdown.load(Ordering::Relaxed) {
        return true;
    }
    let dead = {
        let mut s = state.borrow_mut();
        let streamed = s.ever_streamed;
        s.route.reconcile(streamed);
        std::mem::take(&mut s.route.dead)
    };
    for key in dead {
        let removed = state.borrow_mut().retire(&key);
        // Native destruction can re-enter PipeWire. Hold no state borrow.
        drop(removed);
    }
    // Keep desired sources until the registry removes them. A disconnected
    // tap can then be reopened even when no new node info event follows.
    let adds: Vec<_> = {
        let s = state.borrow();
        s.route
            .wanted
            .iter()
            .filter(|(key, _)| !s.substreams.contains_key(*key))
            .map(|(key, source)| (key.clone(), source.clone()))
            .collect()
    };
    for (key, source) in adds {
        match open_substream(state, &key, source) {
            Ok(opened) => {
                state.borrow_mut().substreams.insert(key, opened);
            }
            Err(e) => {
                let mut s = state.borrow_mut();
                s.linked.remove(&key);
                s.mixer.borrow_mut().remove_source(&key);
                log::warn!("loopback: cannot open {key}: {e}");
            }
        }
    }
    let mut s = state.borrow_mut();
    if s.running {
        s.mixer.borrow_mut().flush_due(monotonic_ns());
    }
    if s.fatal.is_some() {
        return true;
    }
    if !s.running {
        if s.ever_streamed {
            return true;
        }
        if s.route.wanted.is_empty() {
            s.fatal = Some("no audio output to capture".into());
        } else if s.started.elapsed() >= START_TIMEOUT {
            s.fatal = Some("no system audio could be opened in time".into());
        }
    } else if let Err(detail) = s.check_recovery(Instant::now()) {
        s.fatal = Some(detail.into());
    }
    s.fatal.is_some()
}

impl Thread {
    fn new(
        core: pw::core::CoreRc,
        target: &LoopbackTarget,
        producer: Producer,
        shared: Shared,
    ) -> Self {
        let origin_ns = monotonic_ns();
        shared.start_ns.store(origin_ns, Ordering::Release);
        Self {
            core,
            mixer: Rc::new(RefCell::new(Mixer::new(
                origin_ns,
                producer,
                shared.captured_frames.clone(),
            ))),
            shared,
            substreams: HashMap::new(),
            route: Routing::new(target),
            linked: HashSet::new(),
            ever_streamed: false,
            running: false,
            fatal: None,
            started: Instant::now(),
            recovering: None,
        }
    }

    fn finish(&mut self) {
        self.mixer.borrow_mut().finish();
        if let Some(detail) = self.fatal.take() {
            self.shared.stream_error.store(true, Ordering::Relaxed);
            log::error!("loopback stream error: {detail}");
        }
    }

    fn retire(&mut self, key: &str) -> Option<Substream> {
        if self.linked.remove(key) {
            self.shared.discontinuities.fetch_add(1, Ordering::Relaxed);
        }
        self.mixer.borrow_mut().remove_source(key);
        self.substreams.remove(key)
    }

    fn check_recovery(&mut self, now: Instant) -> Result<(), &'static str> {
        if !self.linked.is_empty() || self.route.playback_gap()? {
            self.recovering = None;
        } else if now.duration_since(*self.recovering.get_or_insert(now)) >= START_TIMEOUT {
            return Err("could not reconnect to system audio");
        }
        Ok(())
    }

    fn stream_state(&mut self, key: &str, new: pw::stream::StreamState) {
        use pw::stream::StreamState;
        self.mixer
            .borrow_mut()
            .set_paused(key, new == StreamState::Paused);
        match new {
            StreamState::Streaming => {
                self.ever_streamed = true;
                self.linked.insert(key.to_owned());
            }
            // The app may create a replacement stream well before resuming
            // playback. Only Streaming can satisfy the initial startup gate.
            StreamState::Paused if self.route.per_app() => {
                self.linked.insert(key.to_owned());
            }
            StreamState::Error(_) | StreamState::Unconnected => {
                self.route.dead.push(key.to_owned())
            }
            StreamState::Connecting | StreamState::Paused => {}
        }
    }
}

/// Create and connect one capture substream for `source`. Marks the thread
/// state streaming on its first Streaming transition and queues the key as
/// dead on an error, both from the callback (same thread, short borrows).
fn open_substream(
    state: &Rc<RefCell<Thread>>,
    key: &str,
    source: Source,
) -> Result<Substream, pw::Error> {
    let (core, mixer, discontinuities) = {
        let s = state.borrow();
        (
            s.core.clone(),
            s.mixer.clone(),
            s.shared.discontinuities.clone(),
        )
    };
    let mut props = properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Music",
    };
    match &source {
        Source::StreamNode(serial) => {
            // Plain capture: `target.object` on a stream node taps exactly
            // that node's audio (measured; see the module docs).
            props.insert(*pw::keys::TARGET_OBJECT, serial.clone());
            // If the app vanishes during linking, WirePlumber must not
            // redirect this tap to an unrelated default capture source.
            props.insert("node.dont-fallback", "true");
        }
        Source::SinkMonitor(sink) => {
            props.insert(*pw::keys::STREAM_CAPTURE_SINK, "true".to_string());
            props.insert(*pw::keys::TARGET_OBJECT, sink.clone());
        }
    }
    let stream = pw::stream::StreamRc::new(core, "hark-loopback", props)?;

    // Thread owns each listener. Weak callbacks avoid retaining the entire
    // capture graph after the loop has stopped.
    let on_state = Rc::downgrade(state);
    let error_key = key.to_string();
    let source_key = key.to_owned();
    mixer.borrow_mut().add_source(key);
    let mut clock = PacketClock::default();
    let bytes = format_pod();
    let header = header_pod();
    let mut params = [
        Pod::from_bytes(&bytes).expect("fixed POD serializes"),
        Pod::from_bytes(&header).expect("fixed POD serializes"),
    ];
    let listener = stream
        .add_local_listener_with_user_data(())
        .state_changed(move |_, _, old, new| {
            let Some(state) = on_state.upgrade() else {
                return;
            };
            if old != new {
                if matches!(new, pw::stream::StreamState::Error(_)) {
                    log::warn!("loopback substream {error_key} failed");
                } else {
                    log::info!("loopback substream {error_key}: {new:?}");
                }
                state.borrow_mut().stream_state(&error_key, new);
            }
        })
        .process(move |stream, _| {
            use pw::spa::buffer::meta::{MetaHeader, MetaHeaderFlags};
            while let Some(mut buffer) = stream.dequeue_buffer() {
                let meta = buffer.find_meta::<MetaHeader>();
                let pts = meta
                    .and_then(|m| u64::try_from(m.pts()).ok())
                    .filter(|ns| *ns > 0);
                let flags = meta.map_or(MetaHeaderFlags::empty(), MetaHeader::flags);
                if flags.intersects(MetaHeaderFlags::DISCONT | MetaHeaderFlags::CORRUPTED) {
                    discontinuities.fetch_add(1, Ordering::Relaxed);
                }
                let datas = buffer.datas_mut();
                let Some(data) = datas.first_mut() else {
                    continue;
                };
                let offset = data.chunk().offset() as usize;
                let size = data.chunk().size() as usize;
                let Some(bytes) = data.data() else { continue };
                let Some(bytes) = offset
                    .checked_add(size)
                    .and_then(|end| bytes.get(offset..end))
                else {
                    discontinuities.fetch_add(1, Ordering::Relaxed);
                    continue;
                };
                if bytes.len() % 4 != 0 {
                    discontinuities.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let cycle_ns = stream
                    .time()
                    .ok()
                    .and_then(|time| u64::try_from(time.now()).ok())
                    .filter(|ns| *ns > 0)
                    .unwrap_or_else(monotonic_ns);
                let packet_ns = clock.start(pts, cycle_ns, bytes.len() / 4);
                let silent = flags.intersects(MetaHeaderFlags::GAP | MetaHeaderFlags::CORRUPTED);
                let mut batch = [0f32; PUSH_BATCH];
                for (i, part) in bytes.chunks(PUSH_BATCH * 4).enumerate() {
                    let count = part.len() / 4;
                    for (output, sample) in batch.iter_mut().zip(part.as_chunks::<4>().0) {
                        *output = if silent {
                            0.0
                        } else {
                            f32::from_le_bytes(*sample)
                        };
                    }
                    let offset_ns =
                        (i * PUSH_BATCH) as u64 * 1_000_000_000 / u64::from(LOOPBACK_RATE);
                    if mixer
                        .borrow_mut()
                        .push(&source_key, packet_ns + offset_ns, &batch[..count])
                        > 0
                    {
                        discontinuities.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        })
        .register()?;
    stream.connect(
        pw::spa::utils::Direction::Input,
        None,
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
        &mut params,
    )?;
    Ok(Substream {
        _listener: listener,
        _owner: stream,
    })
}

/// Ask for per-buffer PTS; stream timing remains the compatibility fallback.
fn header_pod() -> Vec<u8> {
    use pw::spa::pod::{Object, Property, Value};
    use pw::spa::utils::Id;
    let object = Object {
        type_: pw::spa::utils::SpaTypes::ObjectParamMeta.as_raw(),
        id: pw::spa::param::ParamType::Meta.as_raw(),
        properties: vec![
            Property::new(
                pw::spa::sys::SPA_PARAM_META_type,
                Value::Id(Id(pw::spa::sys::SPA_META_Header)),
            ),
            Property::new(
                pw::spa::sys::SPA_PARAM_META_size,
                Value::Int(std::mem::size_of::<pw::spa::sys::spa_meta_header>() as i32),
            ),
        ],
    };
    pw::spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &Value::Object(object),
    )
    .expect("fixed metadata POD serializes")
    .0
    .into_inner()
}

/// Nanoseconds on `CLOCK_MONOTONIC`, the clock `Instant` is built from.
fn monotonic_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: writes into a local timespec owned by this call.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut ts) };
    (ts.tv_sec as u64) * 1_000_000_000 + ts.tv_nsec as u64
}

/// The EnumFormat POD: F32LE, 16 kHz, mono.
fn format_pod() -> Vec<u8> {
    let mut info = pw::spa::param::audio::AudioInfoRaw::new();
    info.set_format(pw::spa::param::audio::AudioFormat::F32LE);
    info.set_rate(LOOPBACK_RATE);
    info.set_channels(1);
    let mut position = [0; pw::spa::param::audio::MAX_CHANNELS];
    position[0] = pw::spa::sys::SPA_AUDIO_CHANNEL_MONO;
    info.set_position(position);
    let obj = pw::spa::pod::Object {
        type_: pw::spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: pw::spa::param::ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    };
    pw::spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &pw::spa::pod::Value::Object(obj),
    )
    .expect("serializing a fixed POD cannot fail")
    .0
    .into_inner()
}

/// `ppid` from `/proc/<pid>/stat`, or `None` if the process vanished. Field
/// 4, after the parenthesised comm that may itself contain spaces.
fn parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after = stat.rsplit(')').next()?;
    after.split_whitespace().nth(1)?.parse().ok()
}

/// Does `pid`'s ancestry reach `root`? A dead intermediate parent breaks the
/// chain (the orphan was reparented), which is the same limitation the
/// Windows process tree has.
fn is_descendant(pid: u32, root: u32) -> bool {
    if pid == root {
        return true;
    }
    let mut cursor = pid;
    // Bounded by the pid space, not by trust in /proc consistency.
    for _ in 0..4_194_304 {
        match parent_of(cursor) {
            Some(p) if p == root => return true,
            Some(p) if p != cursor => cursor = p,
            _ => return false,
        }
    }
    false
}

/// Accept either a bare node name or a `{"name":"..."}` metadata object.
fn default_sink_name(value: &str) -> Option<&str> {
    let value = value.trim();
    if !value.starts_with('{') {
        return (!value.is_empty()).then_some(value);
    }
    // The one field needed from the session manager's JSON. Node names
    // cannot contain quotes or escapes, so a targeted scan beats a parser.
    let key = value.find("\"name\"")?;
    let rest = &value[key + 6..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    let quoted = rest.strip_prefix('"')?;
    let end = quoted.find('"')?;
    let name = &quoted[..end];
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    fn private_peer() -> (pw::main_loop::MainLoopRc, pw::core::CoreRc, UnixStream) {
        let config_dir = tempfile::tempdir().unwrap();
        let config = config_dir.path().join("client.conf");
        std::fs::write(
            &config,
            "context.modules = [ { name = libpipewire-module-protocol-native } ]",
        )
        .unwrap();
        pw::init();
        let mainloop = pw::main_loop::MainLoopRc::new(None).unwrap();
        let props = properties! {
            "config.name" => config.to_str().unwrap(),
        };
        let context = pw::context::ContextRc::new(&mainloop, Some(props)).unwrap();
        let (client, peer) = UnixStream::pair().unwrap();
        let core = context.connect_fd_rc(client.into(), None).unwrap();
        (mainloop, core, peer)
    }

    #[test]
    fn discovery_timeout_and_disconnect_exit_the_real_pipewire_loop() {
        for disconnect in [false, true] {
            let (mainloop, core, peer) = private_peer();
            let peer = (!disconnect).then_some(peer);
            let error = roundtrip(&mainloop, &core, Duration::from_millis(50)).unwrap_err();
            assert_eq!(
                error.kind(),
                if disconnect {
                    std::io::ErrorKind::ConnectionAborted
                } else {
                    std::io::ErrorKind::TimedOut
                }
            );
            drop(peer);
        }
    }

    #[test]
    fn disconnect_after_discovery_flushes_pending_audio_and_latches_track_loss() {
        let (mainloop, core, peer) = private_peer();
        let (producer, consumer) = ring(1024);
        let shared = Shared::default();
        let state = Rc::new(RefCell::new(Thread::new(
            core.clone(),
            &LoopbackTarget::ExcludeTree(7),
            producer,
            shared.clone(),
        )));
        {
            let mut s = state.borrow_mut();
            s.running = true;
            let mut mixer = s.mixer.borrow_mut();
            mixer.add_source("one");
            mixer.add_source("two");
            mixer.push("one", shared.start_ns.load(Ordering::Acquire), &[0.5; 137]);
        }
        assert_eq!(consumer.total_written(), 0);
        let _listener = watch_connection(&mainloop, &core, state.clone());
        let quit = mainloop.clone();
        let guard = mainloop.loop_().add_timer(move |_| quit.quit());
        guard
            .update_timer(Some(Duration::from_secs(1)), None)
            .into_result()
            .unwrap();
        drop(peer);
        mainloop.run();
        state.borrow_mut().finish();
        assert!(shared.stream_error.load(Ordering::Relaxed));
        assert_eq!(consumer.read_range(0, 137).unwrap(), vec![0.5; 137]);
    }

    #[test]
    fn first_app_stream_can_disappear_before_the_startup_tick() {
        use pw::stream::StreamState;
        let (_mainloop, core, _peer) = private_peer();
        let (producer, _) = ring(1024);
        let pid = std::process::id();
        let state = Rc::new(RefCell::new(Thread::new(
            core,
            &LoopbackTarget::IncludeTree(pid),
            producer,
            Shared::default(),
        )));
        {
            let mut s = state.borrow_mut();
            s.route.add_sink(1, "unrelated".into());
            s.route.app_node(2, "41", pid);
            s.stream_state("stream:41", StreamState::Streaming);
            s.route.remove(2);
        }
        assert!(tick(&state), "let the recorder start");
        assert!(state.borrow().fatal.is_none());
        state.borrow_mut().running = true;
        assert!(!tick(&state), "keep the app tap alive");
        let mut s = state.borrow_mut();
        assert!(s.route.wanted.is_empty());
        s.route.app_node(2, "47", pid);
        assert!(s.route.wanted.contains_key("stream:47"));
        s.stream_state("stream:47", StreamState::Paused);
        let now = Instant::now();
        assert!(s.check_recovery(now).is_ok());
        assert!(s.check_recovery(now + START_TIMEOUT * 2).is_ok());
    }

    #[test]
    fn paused_replacement_keeps_silence_flowing_and_preserves_the_resume_margin() {
        use pw::stream::StreamState;
        let (_mainloop, core, _peer) = private_peer();
        let (producer, consumer) = ring(10 * LOOPBACK_RATE as usize);
        let mut s = Thread::new(
            core,
            &LoopbackTarget::IncludeTree(std::process::id()),
            producer,
            Shared::default(),
        );
        let origin = s.shared.start_ns.load(Ordering::Acquire);
        s.mixer.borrow_mut().add_source("old");
        s.stream_state("old", StreamState::Streaming);
        s.running = true;
        s.mixer.borrow_mut().push("old", origin, &[0.25; 160]);
        s.retire("old");
        s.mixer.borrow_mut().add_source("replacement");
        s.stream_state("replacement", StreamState::Paused);

        // Drain every 100 ms for longer than both the ring and the watchdog.
        let mut read = 160;
        for tick in 1..=1_210_u64 {
            s.mixer.borrow_mut().flush_due(origin + tick * 100_000_000);
            let written = consumer.total_written();
            assert_eq!(written, (tick * 1_600).saturating_sub(4_000).max(160));
            assert!(consumer
                .read_range(read, written)
                .unwrap()
                .iter()
                .all(|x| *x == 0.0));
            read = written;
        }
        assert_eq!(
            s.shared.captured_frames.load(Ordering::Acquire),
            121 * 16_000
        );

        // The first buffer resumes 125 ms behind the graph clock. Its audio
        // must still fit into the 250 ms that the mixer held back.
        s.stream_state("replacement", StreamState::Streaming);
        let now = origin + 121_000_000_000;
        assert_eq!(
            s.mixer
                .borrow_mut()
                .push("replacement", now - 125_000_000, &[0.5; 160]),
            0
        );
        let written = consumer.total_written();
        let resumed = consumer.read_range(read, written).unwrap();
        assert_eq!(resumed.len(), 2_160);
        assert!(resumed[..2_000].iter().all(|x| *x == 0.0));
        assert_eq!(&resumed[2_000..], &[0.5; 160]);
        s.mixer.borrow_mut().add_source("other");
        s.stream_state("other", StreamState::Paused);
        s.mixer.borrow_mut().flush_due(now + 1_000_000_000);
        assert_eq!(
            consumer.total_written(),
            121 * 16_000,
            "one tap is still streaming"
        );
    }

    #[test]
    fn unconnected_stream_is_retired_and_recovery_is_bounded() {
        use pw::stream::StreamState;

        let (_mainloop, core, _peer) = private_peer();
        let (producer, _) = ring(1024);
        let mut s = Thread::new(
            core,
            &LoopbackTarget::ExcludeTree(7),
            producer,
            Shared::default(),
        );
        let key = "monitor:default";
        let now = Instant::now();
        s.route.add_sink(1, "sink".into());
        s.route.reconcile(false);
        s.stream_state(key, StreamState::Streaming);
        s.stream_state(key, StreamState::Paused);
        assert!(s.route.dead.is_empty());
        s.stream_state(key, StreamState::Unconnected);
        assert_eq!(s.route.dead, [key]);
        assert!(s.route.wanted.contains_key(key));
        s.retire(key);
        assert_eq!(s.shared.discontinuities.load(Ordering::Relaxed), 1);
        assert!(s.check_recovery(now).is_ok());
        s.stream_state(key, StreamState::Streaming);
        assert!(s.check_recovery(now + START_TIMEOUT).is_ok());
        s.retire(key);
        assert!(s.check_recovery(now + START_TIMEOUT).is_ok());
        assert!(s.check_recovery(now + START_TIMEOUT * 2).is_err());
    }

    #[test]
    fn registrations_always_release_the_listener_before_its_owner() {
        struct Witness<'a>(&'a RefCell<Vec<&'static str>>, &'static str);
        impl Drop for Witness<'_> {
            fn drop(&mut self) {
                self.0.borrow_mut().push(self.1);
            }
        }
        let order = RefCell::new(Vec::new());
        let registration = || Registration {
            _owner: Witness(&order, "owner"),
            _listener: Witness(&order, "listener"),
        };
        let mut live = HashMap::from([(1, registration()), (2, registration())]);
        drop(live.remove(&1));
        drop(live);
        assert_eq!(*order.borrow(), ["listener", "owner", "listener", "owner"]);
    }

    #[test]
    fn missing_app_stream_queues_the_existing_default_sink_before_startup_failure() {
        let mut route = Routing::new(&LoopbackTarget::IncludeTree(std::process::id()));
        route.set_default_sink(Some("default-sink"));
        route.reconcile(false);
        assert!(
            matches!(route.wanted.get("monitor:default"), Some(Source::SinkMonitor(name)) if name == "default-sink")
        );
        assert!(!route.per_app());
        route.app_node(7, "45", std::process::id());
        route.reconcile(false);
        assert_eq!(route.wanted.len(), 1);
        assert!(route.dead.is_empty());
    }

    #[test]
    fn default_sink_metadata_requires_a_nonempty_name() {
        assert_eq!(
            default_sink_name("  alsa_output.pci-1  "),
            Some("alsa_output.pci-1")
        );
        assert_eq!(
            default_sink_name(r#"{"name":"alsa_output.pci-0000_00_1f.3","device":42}"#),
            Some("alsa_output.pci-0000_00_1f.3")
        );
        assert_eq!(default_sink_name(""), None);
        assert_eq!(default_sink_name(r#"{"other":1}"#), None);
        assert_eq!(default_sink_name(r#"{"name":""}"#), None);
    }

    #[test]
    fn a_process_is_its_own_tree_root_but_init_is_not_our_child() {
        let me = std::process::id();
        assert!(is_descendant(me, me));
        if me != 1 {
            assert!(!is_descendant(1, me));
        }
    }

    #[test]
    fn the_monotonic_clock_reads_sanity() {
        let a = monotonic_ns();
        std::thread::sleep(Duration::from_millis(2));
        let b = monotonic_ns();
        assert!(b > a, "monotonic time must advance ({a} -> {b})");
    }
}
