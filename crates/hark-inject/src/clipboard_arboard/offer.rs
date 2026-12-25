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
    pub(super) fn capturable(&self) -> bool {
        let mut supported = false;
        for format in &self.formats {
            if format
                .get(..6)
                .is_some_and(|s| s.eq_ignore_ascii_case("image/"))
                || matches!(format.as_str(), "PIXMAP" | "BITMAP")
            {
                return false;
            }
            supported |= plain(format) || matches!(format.as_str(), "text/html" | "text/uri-list");
        }
        supported
    }

    pub(super) fn plain_text_only(&self) -> bool {
        self.formats.iter().any(|s| plain(s))
            && self
                .formats
                .iter()
                .all(|s| plain(s) || matches!(s.as_str(), "TARGETS" | "SAVE_TARGETS"))
    }
}

// arboard reads one unspecified seat but writes and clears every seat. Even
// an empty clipboard is safe to replace only on the same single seat.
#[derive(Default)]
pub(super) struct WaylandSeat(Option<u32>);

impl WaylandSeat {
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
            if seat.version >= 2 && *self.0.get_or_insert(seat.name) == seat.name {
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
                return Ok(Some(Offer {
                    owner: None,
                    formats,
                }))
            }
            Err(paste::Error::ClipboardEmpty) => return Ok(None),
            Err(paste::Error::MissingProtocol { .. }) => {}
            Err(_) => {
                return Err(BackendError::Other(
                    "cannot inspect Wayland clipboard".into(),
                ))
            }
        }
    }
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
