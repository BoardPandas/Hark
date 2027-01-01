# hark-hotkey rules

- **The message pump IS the hook.** `WH_KEYBOARD_LL` delivers callbacks only
  while the installing thread runs its `GetMessageW`/`DispatchMessageW` loop.
  The hook thread's entire body must be that loop: it can never sleep, park,
  do other work, or be shared with the cpal or pipeline threads.
- **Always feed `LLKHF_INJECTED` through as `injected`.** enigo's synthesized
  Ctrl+V IS seen by our own hook; the tracker drops injected events or
  dictation paste-injects into an infinite PTT loop. The injected-flag
  contract has regressed across enigo versions before (RustDesk #14667):
  enigo stays pinned and the real-HW check that our hook ignores our own
  Ctrl+V guards every enigo upgrade.
- **Keep the callback lean.** Windows silently removes low-level hooks that
  exceed `LowLevelHooksTimeout`: map the VK, feed the tracker, send, return.
  Never block, never do I/O in the callback.
- **A hook does not see every release, so the tracker is polled while a chord
  is held.** Releases on another desktop (lock screen, UAC, Ctrl+Alt+Del),
  across a sleep/resume, or after Windows quietly unhooks a slow callback never
  arrive, and one lost release wedges the tracker `engaged` forever: the
  recording never ends, the pill never goes away, and no later press produces
  an edge either. A `SetTimer` thread timer, armed only between engage and
  disengage, calls `ChordTracker::resync_released` (`GetAsyncKeyState`) and
  emits `PttEvent::UpMissed`. It runs inline in the pump — a thread timer has
  no window, so `DispatchMessageW` would drop `WM_TIMER` — and must stay a
  handful of key-state reads: the pump is still the hook's lifeline.
- **Heal releases only, never presses.** Synthesizing a press from a poll would
  let a chord the user was already holding start a dictation nobody asked for.
- **A key another program swallows reads "up" for the whole hold, so
  auto-repeat outranks the poll until the poll has confirmed the key.** A
  remapper's hook later in the chain (PowerToys Keyboard Manager mapping F12 to
  Ctrl+F13, in the field) takes the press after Hark sees it, and Windows never
  registers it. Trusting the poll ended every hold at the first tick and
  auto-repeat re-engaged it: four dictations a second. `resync_released`
  releases a never-confirmed member only after the hook has been quiet on it for
  `HELD_EVIDENCE` (1.5 s, past the slowest repeat delay); a confirmed member
  heals on the next tick exactly as before. The first repeat of an unconfirmed
  member reads key state once — on the repeat, never the first press, which
  reads "up" regardless — and a mismatch sends `PttEvent::Intercepted` once.
  That event is advisory: it must never arm or disarm the watchdog. Not
  detectable: a remapper whose hook runs *before* Hark's, because then Hark sees
  only the injected replacement, which it ignores by design.
- **Observe, never swallow — with exactly one exception.** Default: always
  `CallNextHookEx`. Skipping it starves every earlier-registered hook, the
  target window proc, `RegisterHotKey` hotkeys and Raw Input, in every app on
  the machine. `swallow` is a stack local initialised `false`, so every path
  that is not the exception — an unmapped VK, an armed capture tap, a lost
  receiver — falls through unchanged. The Ctrl+Win default needs no
  swallowing: Windows marks a Win press "used in a chord" when another key
  goes down while it is held, so the Start menu does not fire on release.
  **The exception:** a Caps Lock or Scroll Lock key-down, when it is a member
  of the running chord and the tracker is engaged, so a dictation does not
  also flip the lock. `ChordTracker::swallow` is the whole policy and it is
  pure. Every clause is load-bearing:
  - **Key-down only.** The toggle rides the make code; swallowing a release
    buys nothing and is the only way to leave a lock key stuck from the
    system's point of view. Down-only makes that state unrepresentable.
  - **Derived from `engaged`, never from a physical poll.** A poll is strictly
    weaker than the engage condition and would fire with no dictation running.
    The invariant that makes this defensible is that *every swallowed
    keystroke has a visible dictation attached to it*.
  - **Never a 1-key chord.** "All the other members are held" is vacuously
    true when there are none, which would kill Caps Lock globally, forever.
  - **Never with Alt or Win in the chord.** A swallowed press is invisible to
    Windows, so it cannot mark them "used in a chord" and the Start menu or
    menu bar pops on every dictation.
  - **Never Num Lock.** Windows applies its toggle above the hook, so
    swallowing eats the keystroke and the lock flips anyway.
  - **Never two locks in one chord.** The suppressed member reads "up" all
    hold, so the chord needs a member the watchdog can still read truthfully.
  - **`resync_released` skips the suppressed member.** It never reaches the
    system, so polling it would fire a bogus `UpMissed` at the first tick and
    paste a quarter second of audio at the cursor on every dictation.
  Known and accepted: the lock key must be pressed **last** (press it first
  and it toggles), and screen readers that use Caps Lock as their modifier
  lose it for that chord. `[hotkey] swallow_lock_keys = false` restores the
  observe-only hook exactly.
- **Edge semantics live in `edges.rs` only** (pure, exhaustively tested):
  engage on last chord member down, disengage on first up, auto-repeat
  filtered, non-chord keys ignored.
- **Esc is observed, never swallowed and never bindable.** It has no `PttKeyCode`; each hook reports it through `ShortcutTracker::on_escape`, only when `Shortcuts::escape` is set (hands-free dictation on), never while a recorder is armed and never with a modifier held. What it means is decided in `hark-pipeline/src/hands_free.rs`, which also owns every double-tap rule. Do not put timers or a latch in the hook.
- **Platform seam:** `spawn_listener(chord, swallow_locks, tx)` retains the dictation-only entry point; the desktop app owns `spawn_shared_listener` to multiplex dictation and the optional meeting toggle through one native Windows or macOS hook.
  `hook_mac.rs` (CGEventTap) implements the same
  signature and feed the same `edges.rs` tracker; the tap thread owns its own
  `CFRunLoop` and must not fight the egui/winit main loop.

## Shared Windows shortcuts

- `ShortcutTracker` composes the existing chord trackers. Meetings emits only on a physical engage edge; repeats, injected events, and release recovery never toggle it. Keep the watchdog active while either chord is engaged.
- The meeting chord observes keys only. Lock-key swallowing remains a dictation-only policy, disabled when there is no dictation worker. An armed capture tap bypasses both trackers.
- Reject equal chords and either-direction subsets using order-independent key sets. Routing runs on a separate dispatcher, never inside the hook callback. Listener teardown closes input before the dictation worker is dropped.

## Linux (`hook_linux.rs`, evdev)

- **evdev, never an X11 grab.** X11 grab APIs are invisible to a Wayland
  compositor, and Wayland is the default session on GNOME and KDE — an X11 hook
  would leave push-to-talk silently dead for most Linux users. Reading
  `/dev/input/event*` sits below the display server, so one implementation
  covers X11, Wayland and a bare TTY. The cost is a permission: the user must
  be in the `input` group.
- **One thread owns every device.** `poll(2)` over all keyboard fds plus a
  shutdown self-pipe; the tracker, the watchdog and the hotplug rescan all run
  on it, so nothing locks the tracker and no edge is observed out of order.
- **The rescan opens only new or changed nodes, and never during a hold.**
  Closing an evdev node waits for a kernel RCU grace period on the thread that
  reads the keys, so reopening every node each pass delivered presses and
  releases late. `evdev_nodes.rs` compares inode, device number, mode and ctime
  with the last listing instead; do not go back to `evdev::enumerate` here. A
  node that will not open is retried with backoff and never given up on.
- **`engaged` must clear when the watchdog heals a hold.** The rescan waits for
  it, so a stale `true` would leave a replugged keyboard unread for good.
- **Skip devices named `Hark*`.** There is no `LLKHF_INJECTED` here: our own
  uinput paste keyboard is indistinguishable from hardware once its events
  reach `/dev/input`, and reading it back re-triggers the chord forever.
  `hark-inject` names its device `Hark Virtual Keyboard`; both crates key off
  the bare app name so a rename cannot desynchronise them.
- **Auto-repeat (`value == 2`) is dropped.** The tracker deals in edges, and a
  held chord would otherwise manufacture a down every ~30 ms and inflate the
  recorder's counter into nonsense.
- **`swallow_locks` is inert, and says so.** Suppressing one key needs
  `EVIOCGRAB`, which takes the device exclusively — every other keystroke would
  stop reaching the focused app. The listener logs the setting as having no
  effect rather than silently ignoring it.
- **`Oem8` has no evdev counterpart, and that is correct.** `VK_OEM_8` is a
  Win32 virtual-key artifact ("miscellaneous, varies by keyboard"), not a
  physical position, so `key_to_evdev` returns `None` for it and a chord
  containing it is reported unbindable. Do not map it to a neighbour to make a
  test pass; a test pins it as the *only* unmapped key.
- **No polled scanner.** The Windows hook needs one because it stops being
  called while our own window has focus (LL-G HIGH). evdev has no such hole, so
  the recorder's `polled` counter stays honestly at zero.
- **The permission failure is phrased as the fix.** `HotkeyError::Install`
  carries the `usermod -aG input` instruction, because it reaches the Settings
  window and the user is the only one who can act on it. `has_unreadable_nodes`
  is what separates "no keyboard" from "no permission" — a node
  that will not open is only queued for retry, so the two look identical without it.

## macOS (`hook_mac.rs`, CGEventTap)

- A listen-only session tap owns a dedicated Core Foundation run loop; never
  attach it to the AppKit/winit main loop. Native resources stay on that thread.
- Use the side-specific device flags for modifier changes: an aggregate Command
  flag stays set while either side is held. Ignore software-source PIDs,
  including Hark's own enigo events, before routing or recording keys.
- Pump in bounded intervals for shutdown and release recovery. Never synthesize
  presses from a poll. Clear stale holds when capture starts/stops or the OS
  disables the tap; re-enable a disabled tap from its callback.
- Caps Lock has toggle semantics in Quartz, so reject it for held shortcuts.
  Scroll Lock, F21–F24 and Oem8 have no native mapping and fail with guidance.
  Function keys may require Fn or the system's standard-function-key setting.
- Config uses portable Win/Alt tokens; labels use Command/Option. Protect
  Command+V from binding and consult native Mac shortcut warnings.
- Input Monitoring controls the listener; Accessibility controls injection.
  Both grants and live keyboard/secure-input behavior require hardware checks.
- **The edit chord may not hold a key that touches the selection.** Keys are
  observed, never swallowed, so the focused app gets every key of the chord
  while the text is still selected: a letter replaces it, an arrow drops it.
  `PttChord::edit_rejection` allows modifiers and F-keys only. The hold ends
  when **every** key is up, not the first, because Hark presses the copy chord
  next and a modifier still held would change it. An edit and a dictation never
  overlap: one recording at a time.
