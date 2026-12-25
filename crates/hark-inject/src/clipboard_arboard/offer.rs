//! arboard cannot list formats. Its image reader only requests image/png,
//! and ContentNotAvailable can mean "unsupported" or even an X11 timeout.
//! Only a missing selection owner/offer proves that it's safe to clear later.

use super::BackendError;
use std::collections::HashSet;
use std::time::{Duration, Instant};
use wayland_client::globals::{registry_queue_init, Global, GlobalListContents};
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection as WaylandConnection, Dispatch, QueueHandle};
use wl_clipboard_rs::paste::{self, ClipboardType, Seat};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, CreateWindowAux, WindowClass};
use x11rb::protocol::Event;

// Data control has no selection owner ID. wl-clipboard-rs offers the usual
// plain text targets alongside this parameterized MIME type. A fresh copy
// of the same text by another app normally lacks the extra target.
pub(super) const TEMPORARY_TEXT: &str = "text/plain;charset=utf-8;x-hark=temporary";

#[derive(PartialEq, Eq)]
pub(super) struct Offer {
    // Wayland data-control exposes MIME types but no selection owner ID.
    pub(super) owner: Option<u32>,
    formats: HashSet<String>,
}

fn plain(format: &str) -> bool {
    matches!(format, "UTF8_STRING" | "STRING" | "TEXT" | "text/plain")
        || format.eq_ignore_ascii_case("text/plain;charset=utf-8")
}

impl Offer {
    pub(super) fn supported_formats(&self) -> impl Iterator<Item = &str> {
        self.formats
            .iter()
            .map(String::as_str)
            .filter(|s| plain(s) || matches!(*s, "text/html" | "text/uri-list"))
    }

    pub(super) fn capturable(&self) -> bool {
        for format in &self.formats {
            if format
                .get(..6)
                .is_some_and(|s| s.eq_ignore_ascii_case("image/"))
                || matches!(format.as_str(), "PIXMAP" | "BITMAP")
            {
                return false;
            }
        }
        self.supported_formats().next().is_some()
    }

    pub(super) fn plain_text_only(&self) -> bool {
        self.formats.iter().any(|s| plain(s))
            && self.formats.iter().all(|s| {
                plain(s) || matches!(s.as_str(), "TARGETS" | "SAVE_TARGETS" | TEMPORARY_TEXT)
            })
    }

    pub(super) fn matches_temporary(&self, verified: Option<&Self>) -> bool {
        self.plain_text_only()
            && (self.owner.is_some() || self.formats.contains(TEMPORARY_TEXT))
            && verified.is_none_or(|prior| prior == self)
    }
}

// wl-clipboard-rs reads one unspecified seat but writes and clears every seat. Even
// an empty clipboard is safe to replace only on the same single seat.
#[derive(Default)]
pub(super) struct WaylandSeat {
    id: Option<u32>,
    data_control: Option<bool>,
}

impl WaylandSeat {
    pub(super) fn uses_data_control(&self) -> bool {
        self.data_control == Some(true)
    }

    fn select(&mut self, native: bool) -> Result<(), BackendError> {
        if *self.data_control.get_or_insert(native) != native {
            return Err(BackendError::Other(
                "clipboard backend changed during paste".into(),
            ));
        }
        Ok(())
    }

    fn check(&mut self) -> Result<(), BackendError> {
        let unavailable = || BackendError::Other("cannot inspect Wayland seats".into());
        let conn = WaylandConnection::connect_to_env().map_err(|_| unavailable())?;
        let (globals, _) = registry_queue_init::<Self>(&conn).map_err(|_| unavailable())?;
        globals.contents().with_list(|list| self.verify(list))
    }

    fn verify(&mut self, globals: &[Global]) -> Result<(), BackendError> {
        let mut seats = globals.iter().filter(|g| g.interface == "wl_seat");
        if let (Some(seat), None) = (seats.next(), seats.next()) {
            // wl-clipboard-rs binds wl_seat version 2.
            if seat.version >= 2 && *self.id.get_or_insert(seat.name) == seat.name {
                return Ok(());
            }
        }
        Err(BackendError::Other(
            "clipboard requires one stable Wayland seat".into(),
        ))
    }
}

// registry_queue_init collects the initial list. Each check takes a fresh
// snapshot, so there is no event loop for subsequent registry changes.
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for WaylandSeat {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &WaylandConnection,
        _: &QueueHandle<Self>,
    ) {
    }
}

pub(super) fn current(seat: &mut WaylandSeat) -> Result<Option<Offer>, BackendError> {
    // Mirror arboard's XWayland fallback when the compositor lacks data
    // control. A failed read on a supported compositor must abort the paste.
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        seat.check()?;
        match paste::get_mime_types(ClipboardType::Regular, Seat::Unspecified) {
            Ok(formats) => {
                seat.select(true)?;
                return Ok(Some(Offer {
                    owner: None,
                    formats,
                }));
            }
            Err(paste::Error::ClipboardEmpty) => {
                seat.select(true)?;
                return Ok(None);
            }
            Err(paste::Error::MissingProtocol { .. }) => {}
            Err(_) => {
                return Err(BackendError::Other(
                    "cannot inspect Wayland clipboard".into(),
                ))
            }
        }
    }
    seat.select(false)?;
    x11_offer().map_err(|_| BackendError::Other("cannot inspect X11 clipboard".into()))
}

fn x11_offer() -> Result<Option<Offer>, Box<dyn std::error::Error>> {
    let (conn, screen) = x11rb::connect(None)?;
    let clipboard = conn.intern_atom(false, b"CLIPBOARD")?.reply()?.atom;
    let owner = conn.get_selection_owner(clipboard)?.reply()?.owner;
    if owner == x11rb::NONE {
        return Ok(None);
    }

    // Request TARGETS on a private window. Dropping the connection releases
    // it even if the owner refuses conversion or never sends SelectionNotify.
    let targets = conn.intern_atom(false, b"TARGETS")?.reply()?.atom;
    let window = conn.generate_id()?;
    conn.create_window(
        0,
        window,
        conn.setup().roots[screen].root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &CreateWindowAux::new(),
    )?;
    conn.convert_selection(window, clipboard, targets, targets, x11rb::CURRENT_TIME)?;
    conn.flush()?;
    let deadline = Instant::now() + Duration::from_millis(100);
    loop {
        if Instant::now() >= deadline {
            return Err("clipboard owner did not answer".into());
        }
        match conn.poll_for_event()? {
            Some(Event::SelectionNotify(event)) if event.property == targets => break,
            Some(Event::SelectionNotify(_) | Event::Error(_)) => {
                return Err("TARGETS unavailable".into())
            }
            _ => std::thread::sleep(Duration::from_millis(1)),
        }
    }

    // Bound both the property and the number of atom name requests. Never
    // interpret a truncated list as proof that no image is offered.
    let reply = conn
        .get_property(false, window, targets, AtomEnum::ATOM, 0, 256)?
        .reply()?;
    if reply.bytes_after != 0 || reply.type_ != u32::from(AtomEnum::ATOM) {
        return Err("invalid TARGETS property".into());
    }
    let names = reply
        .value32()
        .ok_or("invalid TARGETS format")?
        .map(|atom| conn.get_atom_name(atom))
        .collect::<Result<Vec<_>, _>>()?;
    let mut formats = HashSet::new();
    for name in names {
        formats.insert(String::from_utf8(name.reply()?.name)?);
    }
    if conn.get_selection_owner(clipboard)?.reply()?.owner != owner {
        return Err("clipboard owner changed while reading TARGETS".into());
    }
    Ok(Some(Offer {
        owner: Some(owner),
        formats,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wayland_requires_one_unchanged_seat_for_the_entire_paste() {
        let seat = |name| Global {
            name,
            interface: "wl_seat".into(),
            version: 7,
        };
        let output = Global {
            name: 3,
            interface: "wl_output".into(),
            version: 4,
        };
        let mut guard = WaylandSeat::default();
        assert!(guard.verify(&[]).is_err());
        assert!(guard.verify(&[seat(1), seat(2)]).is_err());
        guard.verify(&[seat(1), output]).unwrap();
        guard.verify(&[seat(1)]).unwrap();
        assert!(guard.verify(&[seat(1), seat(2)]).is_err());
        assert!(guard.verify(&[seat(2)]).is_err());
        assert!(guard.verify(&[]).is_err());
    }

    fn offered(targets: &[&str]) -> Offer {
        Offer {
            owner: None,
            formats: targets.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn same_text_under_a_new_owner_or_missing_the_wayland_marker_is_a_new_copy() {
        let ours = offered(&["text/plain", "UTF8_STRING", TEMPORARY_TEXT]);
        assert!(ours.matches_temporary(None));
        assert!(ours.matches_temporary(Some(&ours)));
        assert!(!offered(&["text/plain", "UTF8_STRING"]).matches_temporary(None));
        assert!(!offered(&["text/plain", TEMPORARY_TEXT, "image/png"]).matches_temporary(None));
        let mut x11 = offered(&["UTF8_STRING", "TARGETS", "SAVE_TARGETS"]);
        x11.owner = Some(17);
        assert!(x11.matches_temporary(Some(&x11)));
        let mut other = offered(&["UTF8_STRING", "TARGETS", "SAVE_TARGETS"]);
        other.owner = Some(18);
        assert!(!other.matches_temporary(Some(&x11)));
    }

    #[test]
    fn an_empty_selection_cannot_switch_protocols_during_a_paste() {
        for initial in [false, true] {
            let mut seat = WaylandSeat::default();
            seat.select(initial).unwrap();
            assert_eq!(seat.uses_data_control(), initial);
            assert!(seat.select(!initial).is_err());
        }
    }

    #[test]
    fn image_targets_protect_the_whole_selection_even_with_an_alternate() {
        for targets in [
            &["image/png"][..],
            &["UTF8_STRING", "image/jpeg"],
            &["text/html", "text/plain", "image/png"],
            &["image/webp", "text/uri-list"],
            &["PIXMAP", "STRING"],
            &["image/svg+xml", "text/plain"],
        ] {
            let offer = offered(targets);
            assert!(!offer.capturable(), "{targets:?}");
            assert!(!offer.plain_text_only(), "{targets:?}");
        }
    }

    #[test]
    fn an_unreadable_offer_is_not_an_empty_clipboard() {
        for targets in [
            &[][..],
            &["TARGETS", "SAVE_TARGETS"],
            &["application/octet-stream"],
        ] {
            assert!(!offered(targets).capturable());
        }
    }

    #[test]
    fn only_a_plain_text_offer_can_be_the_temporary_dictation() {
        for targets in [
            &[
                "UTF8_STRING",
                "text/plain;charset=UTF-8",
                "TARGETS",
                "SAVE_TARGETS",
            ][..],
            &["text/plain", "STRING", "TEXT", "UTF8_STRING"],
        ] {
            let offer = offered(targets);
            assert!(offer.capturable());
            assert!(offer.plain_text_only());
        }
        for targets in [
            &["text/html", "text/plain"],
            &["text/uri-list", "UTF8_STRING"],
        ] {
            let offer = offered(targets);
            assert!(offer.capturable());
            assert!(!offer.plain_text_only());
        }
    }
}
