//! PipeWire callbacks update the desired graph. Only the timer retires or
//! creates capture streams, after all changes in a burst have settled.

use super::{default_sink_name, is_descendant, LoopbackTarget};
use std::collections::HashMap;

const MONITOR: &str = "monitor:default";

#[derive(Clone)]
pub(super) enum Source {
    /// `object.serial` of a `Stream/Output/Audio` node.
    StreamNode(String),
    /// `node.name` monitored via `stream.capture.sink`.
    SinkMonitor(String),
}

struct Root {
    pid: u32,
    started: Option<u64>,
}

impl Root {
    fn alive(&self) -> bool {
        self.started.is_some() && self.started == process_start(self.pid)
    }
}

/// Field 22 of /proc/PID/stat distinguishes the original meeting process
/// from a new owner of the same PID. The parenthesised comm may contain ')'.
fn process_start(pid: u32) -> Option<u64> {
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    let fields = std::str::from_utf8(stat.rsplit(|b| *b == b')').next()?).ok()?;
    let mut fields = fields.split_whitespace();
    match fields.next()? {
        "Z" | "X" => None,
        _ => fields.nth(18)?.parse().ok(),
    }
}

#[derive(Default)]
pub(super) struct Routing {
    root: Option<Root>,
    node_keys: HashMap<u32, String>,
    sinks: HashMap<u32, String>,
    default_sink: Option<String>,
    pub wanted: HashMap<String, Source>,
    pub dead: Vec<String>,
}

impl Routing {
    pub fn new(target: &LoopbackTarget) -> Self {
        let mut route = Self::default();
        if let LoopbackTarget::IncludeTree(pid) = *target {
            route.root = Some(Root {
                pid,
                started: process_start(pid),
            });
        }
        route
    }

    pub fn per_app(&self) -> bool {
        self.root.is_some()
    }

    pub fn add_sink(&mut self, id: u32, name: String) {
        self.sinks.insert(id, name);
    }

    pub fn set_default_sink(&mut self, value: Option<&str>) {
        self.default_sink = value.and_then(default_sink_name).map(str::to_owned);
    }

    pub fn app_node(&mut self, id: u32, serial: &str, pid: u32) {
        let Some(root) = &self.root else { return };
        if self.node_keys.contains_key(&id) || !is_descendant(pid, root.pid) || !root.alive() {
            return;
        }
        let key = format!("stream:{serial}");
        self.node_keys.insert(id, key.clone());
        self.wanted
            .insert(key, Source::StreamNode(serial.to_owned()));
    }

    pub fn remove(&mut self, id: u32) {
        if let Some(key) = self.node_keys.remove(&id) {
            self.wanted.remove(&key);
            self.dead.push(key);
        }
        if let Some(name) = self.sinks.remove(&id) {
            if self.default_sink.as_ref() == Some(&name) {
                self.default_sink = None;
            }
            if matches!(self.wanted.get(MONITOR), Some(Source::SinkMonitor(n)) if n == &name) {
                self.wanted.remove(MONITOR);
                self.dead.push(MONITOR.into());
            }
        }
    }

    /// Runs only after both discovery passes. Metadata supersedes the
    /// lowest-id fallback, even if it arrived just before this tick.
    pub fn reconcile(&mut self, ever_streamed: bool) {
        if self.per_app() && (ever_streamed || !self.wanted.is_empty()) {
            return;
        }
        let sink = self.default_sink.as_ref().or_else(|| {
            self.sinks
                .iter()
                .min_by_key(|(id, _)| *id)
                .map(|(_, name)| name)
        });
        if let Some(Source::SinkMonitor(current)) = self.wanted.get(MONITOR) {
            if Some(current) == sink {
                return;
            }
            self.wanted.remove(MONITOR);
            self.dead.push(MONITOR.into());
        }
        if let Some(name) = sink {
            if self.root.take().is_some() {
                log::info!("loopback: no audio stream for the meeting app's process tree; capturing the default sink instead");
            }
            self.wanted
                .insert(MONITOR.into(), Source::SinkMonitor(name.clone()));
        }
    }

    /// Playback streams can disappear between utterances. Keep the graph
    /// watch only while the same app owns this PID.
    pub fn playback_gap(&self) -> Result<bool, &'static str> {
        if let Some(root) = &self.root {
            if self.wanted.is_empty() {
                if !root.alive() {
                    return Err("the meeting app's audio streams are gone");
                }
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(route: &Routing) -> &str {
        assert_eq!(route.wanted.len(), 1);
        let Source::SinkMonitor(name) = &route.wanted[MONITOR] else {
            panic!("expected the default monitor")
        };
        name
    }

    #[test]
    fn latest_metadata_wins_over_fallback_and_intermediate_selections() {
        let mut route = Routing::default();
        route.add_sink(9, "third".into());
        route.add_sink(3, "first".into());
        route.add_sink(5, "second".into());
        route.reconcile(false);
        assert_eq!(monitor(&route), "first");
        route.set_default_sink(Some("second"));
        route.set_default_sink(Some(r#"{"name":"third"}"#));
        route.reconcile(true);
        assert_eq!(monitor(&route), "third");
        assert_eq!(route.dead, [MONITOR]);
        route.dead.clear();
        route.set_default_sink(Some("second"));
        route.set_default_sink(Some("third"));
        route.reconcile(true);
        assert!(route.dead.is_empty());
        route.remove(3);
        route.remove(9);
        route.reconcile(true);
        assert_eq!(monitor(&route), "second");
    }

    #[test]
    fn app_tap_waits_through_gaps_and_follows_only_the_original_process() {
        let pid = std::process::id();
        let mut route = Routing::new(&LoopbackTarget::IncludeTree(pid));
        route.add_sink(1, "unrelated".into());
        route.app_node(2, "18", pid);
        route.reconcile(false);
        assert!(route.wanted.contains_key("stream:18"));
        route.remove(2);
        for _ in 0..100 {
            route.reconcile(true);
            assert_eq!(route.playback_gap(), Ok(true));
            assert!(route.wanted.is_empty());
        }
        route.app_node(2, "29", pid);
        route.reconcile(true);
        assert_eq!(route.playback_gap(), Ok(false));
        assert_eq!(route.wanted.len(), 1);
        assert!(route.wanted.contains_key("stream:29"));
        route.remove(2);
        // Same PID, different process start time.
        let root = route.root.as_mut().unwrap();
        root.started = root.started.map(|start| start.wrapping_add(1));
        route.app_node(2, "32", pid);
        route.reconcile(true);
        assert!(route.playback_gap().is_err());
        assert!(route.wanted.is_empty());
    }
}
