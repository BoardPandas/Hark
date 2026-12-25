use super::*;

#[test]
fn a_foreign_window_with_the_same_title_cannot_parent_a_dialog() {
    let ours = std::process::id();
    let foreign = ours.wrapping_add(1);
    let selected = owned_window(|previous| match previous {
        None => Some((1, foreign)),
        Some(1) => Some((2, 0)), // handle disappeared during lookup
        Some(2) => Some((3, ours)),
        _ => panic!("should stop at Hark's window"),
    });
    assert_eq!(selected, Some(3));
    assert_eq!(
        owned_window(|previous| previous.is_none().then_some((1, foreign))),
        None
    );
}

#[cfg(target_os = "linux")]
#[test]
fn both_save_helpers_suggest_home_and_preserve_the_file_name() {
    let [(_, zenity), (_, kdialog)] = save_helpers(
        Some("/home/Lee Smith".into()),
        "Call notes.txt",
        "Text",
        "txt",
    );
    assert!(zenity
        .iter()
        .any(|arg| arg == "--filename=/home/Lee Smith/Call notes.txt"));
    assert_eq!(kdialog[1], "/home/Lee Smith/Call notes.txt");
    for home in [None, Some("relative".into())] {
        let [(_, zenity), (_, kdialog)] = save_helpers(home, "--call.mp3", "MP3 audio", "mp3");
        assert!(zenity.iter().any(|arg| arg == "--filename=./--call.mp3"));
        assert_eq!(kdialog[1], "./--call.mp3");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn one_show_items_uri_preserves_path_bytes_and_escapes_array_separators() {
    use std::os::unix::ffi::OsStrExt;
    let path = Path::new(std::ffi::OsStr::from_bytes(
        b"/a,b/#?% 100/\xC3\xA9\xFF/audio.mp3",
    ));
    assert_eq!(
        file_uri(path).as_deref(),
        Some("file:///a%2Cb/%23%3F%25%20100/%C3%A9%FF/audio.mp3")
    );
    assert!(file_uri(Path::new("relative/audio.mp3")).is_none());
}
