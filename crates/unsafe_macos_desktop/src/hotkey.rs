#[cfg(any(target_os = "macos", test))]
use std::sync::mpsc::Sender;

use crate::KeyCode;
#[cfg(any(target_os = "macos", test))]
use crate::keycode_map::KEY_SLOTS;
#[cfg(any(target_os = "macos", test))]
use crate::remap::KeyMap;

/// A message from the keyboard tap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HotkeyEvent<C> {
    Command(C),
    /// The user disabled the tap or macOS could not restart it after a timeout.
    TapDisabled,
}

bitflags::bitflags! {
    /// Combine COMMAND, SHIFT, CONTROL, OPTION and FN with `|`, or use NONE.
    /// Caps Lock does not affect matching.
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq, schemars::JsonSchema)]
    #[schemars(with = "String", example = "COMMAND | SHIFT")]
    pub struct Modifiers: u8 {
        const NONE = 0;
        const COMMAND = 1;
        const SHIFT = 1 << 1;
        const CONTROL = 1 << 2;
        const OPTION = 1 << 3;
        const FN = 1 << 4;
    }
}

impl std::fmt::Display for Modifiers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_empty() {
            f.write_str("NONE")
        } else {
            bitflags::parser::to_writer(self, f)
        }
    }
}

impl serde::Serialize for Modifiers {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// What to do instead of delivering a matching key press.
///
/// The tap handles mode changes and synthetic key presses locally.
/// [`Action::Send`] forwards a command to the worker. In iwm, the worker
/// takes a desktop snapshot before the manager chooses a window action.
#[derive(Clone, Copy, Debug, Eq, PartialEq, schemars::JsonSchema, serde::Serialize)]
pub enum Action<M, C> {
    SetMode(M),
    Send(C),
    /// Send an unmodified key press to the taps and apps downstream.
    Press(KeyCode),
}

/// An exact match on mode, modifiers and key after remapping.
#[derive(Clone, Copy, Debug, Eq, PartialEq, schemars::JsonSchema, serde::Serialize)]
pub struct Binding<M, C> {
    pub mode: M,
    pub modifiers: Modifiers,
    pub key: KeyCode,
    pub action: Action<M, C>,
    #[schemars(default)]
    pub repeat: bool,
}

impl<M, C> Binding<M, C> {
    #[must_use]
    pub const fn new(mode: M, modifiers: Modifiers, key: KeyCode, action: Action<M, C>) -> Self {
        Self {
            mode,
            modifiers,
            key,
            action,
            repeat: false,
        }
    }

    /// Find the first binding for a logical key after any physical remaps.
    pub fn find(
        rules: &[Self],
        mode: M,
        key: KeyCode,
        modifiers: Modifiers,
    ) -> Option<(usize, &Self)>
    where
        M: Copy + PartialEq,
    {
        rules
            .iter()
            .enumerate()
            .find(|(_, rule)| rule.mode == mode && rule.key == key && rule.modifiers == modifiers)
    }

    /// Repeat [`Action::Send`] or [`Action::Press`] at the macOS keyboard repeat rate.
    /// Mode switches and Caps Lock changes always run once.
    /// A mode change or a repeat with different modifiers ends repetition until release.
    #[must_use]
    pub const fn repeatable(mut self) -> Self {
        self.repeat = true;
        self
    }
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KeyState {
    Passed,
    Suppressed,
    // Index of the original binding in the immutable rules list.
    Repeating(usize),
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug)]
struct Bindings<C> {
    rules: Vec<Binding<usize, C>>,
    keymap: KeyMap,
    mode: Option<usize>,
    commands: Sender<HotkeyEvent<C>>,
    keys: [KeyState; KEY_SLOTS],
    caps_lock_on: bool,
}

#[cfg(any(target_os = "macos", test))]
impl<C: Copy> Bindings<C> {
    fn new<M: Default + Eq>(
        bindings: impl IntoIterator<Item = Binding<M, C>>,
        keymap: KeyMap,
        commands: Sender<HotkeyEvent<C>>,
        caps_lock_on: bool,
    ) -> Self {
        // Resolve modes once so the Quartz callback never calls consumer-defined Eq or Default.
        let mut modes = vec![M::default()];
        let mut mode_id = |mode: M| {
            if let Some(id) = modes.iter().position(|m| *m == mode) {
                return id;
            }
            modes.push(mode);
            modes.len() - 1
        };
        let rules = bindings
            .into_iter()
            .map(|binding| {
                let mode = mode_id(binding.mode);
                let action = match binding.action {
                    Action::SetMode(next) => Action::SetMode(mode_id(next)),
                    Action::Send(command) => Action::Send(command),
                    Action::Press(key) => Action::Press(key),
                };
                Binding {
                    mode,
                    modifiers: binding.modifiers,
                    key: binding.key,
                    action,
                    repeat: binding.repeat,
                }
            })
            .collect();
        Self {
            rules,
            keymap,
            mode: Some(0),
            commands,
            keys: [KeyState::Passed; KEY_SLOTS],
            caps_lock_on,
        }
    }

    fn key_down(
        &mut self,
        key: KeyCode,
        modifiers: Modifiers,
        repeat: bool,
        post: impl FnOnce(KeyCode) -> bool,
    ) -> bool {
        // Two physical keys can produce the same logical key. Track their releases separately.
        let slot = usize::from(key.raw());
        if repeat {
            let index = match self.keys[slot] {
                KeyState::Passed => return false,
                KeyState::Suppressed => return true,
                KeyState::Repeating(index) => index,
            };
            let rule = &self.rules[index];
            if rule.modifiers != modifiers || !self.perform(rule.action, post) {
                self.keys[slot] = KeyState::Suppressed;
            }
            // Even if delivery failed, the app never saw the original press.
            return true;
        }
        // A fresh press supersedes a release that the tap missed.
        self.keys[slot] = KeyState::Passed;

        let Some(mode) = self.mode else {
            return false;
        };
        let logical = self.keymap.key(key);
        let Some((index, rule)) = Binding::find(&self.rules, mode, logical, modifiers) else {
            return false;
        };
        let repeatable = rule.repeat && !matches!(rule.action, Action::SetMode(_));
        if !self.perform(rule.action, post) {
            return false;
        }
        // Caps Lock changes arrive as flags, without a matching key-up.
        if key != KeyCode::CapsLock {
            self.keys[slot] = if repeatable {
                KeyState::Repeating(index)
            } else {
                KeyState::Suppressed
            };
        }
        true
    }

    fn perform(&mut self, action: Action<usize, C>, post: impl FnOnce(KeyCode) -> bool) -> bool {
        match action {
            Action::SetMode(mode) => {
                self.set_mode(Some(mode));
                true
            }
            Action::Send(command) => {
                let sent = self.commands.send(HotkeyEvent::Command(command)).is_ok();
                if !sent {
                    self.set_mode(None);
                }
                sent
            }
            Action::Press(output) => post(output),
        }
    }

    fn key_up(&mut self, key: KeyCode) -> bool {
        let state = &mut self.keys[usize::from(key.raw())];
        std::mem::replace(state, KeyState::Passed) != KeyState::Passed
    }

    fn caps_lock_changed(&mut self, is_on: bool) -> bool {
        std::mem::replace(&mut self.caps_lock_on, is_on) != is_on
    }

    fn set_mode(&mut self, mode: Option<usize>) {
        self.mode = mode;
        // Returning to the same mode must not restart a previous press.
        for state in &mut self.keys {
            if matches!(state, KeyState::Repeating(_)) {
                *state = KeyState::Suppressed;
            }
        }
    }

    fn reset_mode(&mut self) {
        if self.mode.is_some() {
            self.set_mode(Some(0));
        }
    }

    fn recover(&mut self, caps_lock_on: bool, held: impl Fn(u16) -> bool) {
        self.reset_mode();
        self.caps_lock_on = caps_lock_on;
        // Ask macOS only about keys whose down event we suppressed.
        for (code, state) in (0_u16..).zip(&mut self.keys) {
            if *state != KeyState::Passed && !held(code) {
                *state = KeyState::Passed;
            }
        }
    }

    fn disable(&mut self) {
        if self.mode.is_some() {
            self.set_mode(None);
            let _ = self.commands.send(HotkeyEvent::TapDisabled);
        }
    }
}

#[cfg(target_os = "macos")]
pub use native::{HotkeyTap, HotkeyTapError};

#[cfg(target_os = "macos")]
mod native {
    use std::cell::{OnceCell, RefCell};
    use std::ffi::c_void;
    use std::ptr::{self, NonNull};
    use std::rc::Rc;
    use std::sync::mpsc::Sender;

    use objc2_core_foundation::{CFMachPort, CFRetained, CFRunLoop, kCFRunLoopCommonModes};
    use objc2_core_graphics::{
        CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID,
        CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType,
    };
    use thiserror::Error;

    use super::{Binding, Bindings, HotkeyEvent, KeyMap, Modifiers};
    use crate::KeyCode;

    const EVENT_MASK: u64 = (1 << CGEventType::KeyDown.0)
        | (1 << CGEventType::KeyUp.0)
        | (1 << CGEventType::FlagsChanged.0);

    /// Why the session event tap could not start.
    #[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
    pub enum HotkeyTapError {
        #[error("invalid binding at index {index}: {reason}")]
        InvalidBinding { index: usize, reason: &'static str },
        #[error("invalid remap for {0:?}: use a unique source and map within the same key type")]
        InvalidRemap(KeyCode),
        #[error(
            "allow Accessibility access in System Settings > Privacy & Security > Accessibility, then run again"
        )]
        AccessibilityDenied,
        #[error("the current thread has no Core Foundation run loop")]
        NoCurrentRunLoop,
        #[error("macOS could not start the keyboard event tap")]
        CreateTap,
        #[error("could not create the keyboard event tap's run-loop source")]
        CreateRunLoopSource,
    }

    #[derive(Debug)]
    struct Context<C> {
        bindings: RefCell<Bindings<C>>,
        port: OnceCell<CFRetained<CFMachPort>>,
    }

    /// An active session keyboard tap. Dropping it stops filtering events.
    #[must_use = "keep the guard alive while the keyboard tap is in use"]
    #[derive(Debug)]
    pub struct HotkeyTap<C> {
        context: Rc<Context<C>>,
    }

    impl<C: Copy + 'static> HotkeyTap<C> {
        /// Install a global keyboard tap. Keep the guard and run this thread's run loop.
        ///
        /// The initial mode is `M::default()`. The first exact match wins.
        /// Unmatched keys pass through. Caps Lock matches once per latch change.
        /// Only [`Binding::repeatable`] actions run on system repeats.
        /// The tap suppresses repeats and releases for every key it consumed.
        ///
        /// A synthetic key press does not change the system's Caps Lock setting.
        ///
        /// A failed send stops interception of new presses. If the user disables the tap,
        /// the receiver gets [`HotkeyEvent::TapDisabled`]. Only timeouts trigger a restart.
        ///
        /// # Errors
        ///
        /// Installation requires Accessibility access, a run loop and an active Quartz tap.
        pub fn install<M: Default + Eq>(
            bindings: impl IntoIterator<Item = Binding<M, C>>,
            commands: Sender<HotkeyEvent<C>>,
        ) -> Result<Self, HotkeyTapError> {
            Self::install_with_remaps(bindings, &[], commands)
        }

        /// Install the tap with physical-to-logical keyboard mappings.
        ///
        /// The tap translates each keyboard event once, before shortcut matching.
        /// Apps receive the translated keys and modifiers for shortcuts that pass through.
        /// Dropping the tap stops translation without changing system preferences.
        /// Use both directions for swaps. Use [`super::Action::Press`] for Caps Lock.
        ///
        /// # Errors
        ///
        /// In addition to [`Self::install`] errors, rejects duplicate sources, Caps Lock
        /// remaps and mappings between modifiers and ordinary keys.
        pub fn install_with_remaps<M: Default + Eq>(
            bindings: impl IntoIterator<Item = Binding<M, C>>,
            remaps: &[(KeyCode, KeyCode)],
            commands: Sender<HotkeyEvent<C>>,
        ) -> Result<Self, HotkeyTapError> {
            let keymap = KeyMap::new(remaps).map_err(HotkeyTapError::InvalidRemap)?;
            if !crate::request_accessibility() {
                return Err(HotkeyTapError::AccessibilityDenied);
            }
            let run_loop = CFRunLoop::current().ok_or(HotkeyTapError::NoCurrentRunLoop)?;
            let context = Rc::new(Context {
                bindings: RefCell::new(Bindings::new(bindings, keymap, commands, caps_lock_on())),
                port: OnceCell::new(),
            });
            // SAFETY: The guard owns this context until after its source is invalidated.
            // The source delivers callbacks only on the installing thread.
            let port = unsafe {
                CGEvent::tap_create(
                    CGEventTapLocation::SessionEventTap,
                    CGEventTapPlacement::HeadInsertEventTap,
                    CGEventTapOptions::Default,
                    EVENT_MASK,
                    Some(filter::<C>),
                    Rc::as_ptr(&context).cast_mut().cast(),
                )
            }
            .ok_or(HotkeyTapError::CreateTap)?;
            if !CGEvent::tap_is_enabled(&port) {
                return Err(HotkeyTapError::CreateTap);
            }
            let source = CFMachPort::new_run_loop_source(None, Some(&port), 0)
                .ok_or(HotkeyTapError::CreateRunLoopSource)?;
            context.port.get_or_init(|| port);
            // The run loop retains the source until the port is invalidated.
            // SAFETY: Core Foundation exports a valid run-loop mode constant.
            run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
            Ok(Self { context })
        }

        /// Return to the default mode without losing pending key releases.
        pub fn reset_mode(&self) {
            self.context.bindings.borrow_mut().reset_mode();
        }

        /// Return whether the tap can intercept new shortcuts.
        #[must_use]
        pub fn is_enabled(&self) -> bool {
            self.context.bindings.borrow().mode.is_some()
                && self
                    .context
                    .port
                    .get()
                    .is_some_and(|port| CGEvent::tap_is_enabled(port))
        }
    }

    impl<C> Drop for HotkeyTap<C> {
        fn drop(&mut self) {
            // Stop delivery and invalidate the source before releasing the callback context.
            if let Some(port) = self.context.port.get() {
                port.invalidate();
            }
        }
    }

    fn caps_lock_on() -> bool {
        CGEventSource::flags_state(CGEventSourceStateID::CombinedSessionState)
            .contains(CGEventFlags::MaskAlphaShift)
    }

    fn modifiers(flags: CGEventFlags) -> Modifiers {
        let mut result = Modifiers::NONE;
        result.set(
            Modifiers::COMMAND,
            flags.contains(CGEventFlags::MaskCommand),
        );
        result.set(Modifiers::SHIFT, flags.contains(CGEventFlags::MaskShift));
        result.set(
            Modifiers::CONTROL,
            flags.contains(CGEventFlags::MaskControl),
        );
        result.set(
            Modifiers::OPTION,
            flags.contains(CGEventFlags::MaskAlternate),
        );
        result.set(Modifiers::FN, flags.contains(CGEventFlags::MaskSecondaryFn));
        result
    }

    unsafe extern "C-unwind" fn filter<C: Copy>(
        proxy: CGEventTapProxy,
        kind: CGEventType,
        event: NonNull<CGEvent>,
        user_info: *mut c_void,
    ) -> *mut CGEvent {
        // SAFETY: `install` passes a live Context on this run-loop thread.
        let context = unsafe { &*user_info.cast::<Context<C>>() };
        let Ok(mut bindings) = context.bindings.try_borrow_mut() else {
            return event.as_ptr();
        };
        match kind {
            CGEventType::TapDisabledByUserInput => {
                bindings.disable();
                return event.as_ptr();
            }
            CGEventType::TapDisabledByTimeout => {
                if bindings.mode.is_none() {
                    return event.as_ptr();
                }
                bindings.recover(caps_lock_on(), |code| {
                    CGEventSource::key_state(CGEventSourceStateID::HIDSystemState, code)
                });
                drop(bindings);
                if let Some(port) = context.port.get() {
                    CGEvent::tap_enable(port, true);
                    if !CGEvent::tap_is_enabled(port) {
                        context.bindings.borrow_mut().disable();
                    }
                }
                return event.as_ptr();
            }
            CGEventType::KeyDown | CGEventType::KeyUp | CGEventType::FlagsChanged => {}
            _ => return event.as_ptr(),
        }
        // SAFETY: Quartz owns the keyboard event for the duration of this callback.
        let input = Some(unsafe { event.as_ref() });
        let code = CGEvent::integer_value_field(input, CGEventField::KeyboardEventKeycode);
        // Modifier state travels on every keyboard event, including unknown keycodes.
        let original = CGEvent::flags(input);
        let flags = CGEventFlags::from_bits_retain(bindings.keymap.flags(original.bits()));
        if flags != original {
            CGEvent::set_flags(input, flags);
        }
        let Some(code) = u16::try_from(code).ok().and_then(KeyCode::from_raw) else {
            return event.as_ptr();
        };
        let logical = bindings.keymap.key(code);
        if logical != code {
            CGEvent::set_integer_value_field(
                input,
                CGEventField::KeyboardEventKeycode,
                i64::from(logical.raw()),
            );
        }
        let consumed = if kind == CGEventType::KeyUp {
            bindings.key_up(code)
        } else {
            if kind == CGEventType::FlagsChanged
                && (code != KeyCode::CapsLock
                    || !bindings.caps_lock_changed(flags.contains(CGEventFlags::MaskAlphaShift)))
            {
                return event.as_ptr();
            }
            let repeat = kind == CGEventType::KeyDown
                && CGEvent::integer_value_field(input, CGEventField::KeyboardEventAutorepeat) != 0;
            bindings.key_down(code, modifiers(flags), repeat, |key| post_key(proxy, key))
        };

        if consumed {
            ptr::null_mut()
        } else {
            event.as_ptr()
        }
    }

    fn post_key(proxy: CGEventTapProxy, key: KeyCode) -> bool {
        let key = key.raw();
        let (Some(down), Some(up)) = (
            CGEvent::new_keyboard_event(None, key, true),
            CGEvent::new_keyboard_event(None, key, false),
        ) else {
            return false;
        };
        CGEvent::set_flags(Some(&down), CGEventFlags::empty());
        CGEvent::set_flags(Some(&up), CGEventFlags::empty());
        // SAFETY: The callback's proxy is live. Posting at the proxy skips our own tap.
        unsafe {
            CGEvent::tap_post_event(proxy, Some(&down));
            CGEvent::tap_post_event(proxy, Some(&up));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::{Action, Binding, Bindings, HotkeyEvent, KeyMap, Modifiers};
    use crate::KeyCode::{self, AnsiH, AnsiL, AnsiR, CapsLock, Escape, UpArrow};

    fn setup() -> (Bindings<char>, mpsc::Receiver<HotkeyEvent<char>>) {
        let (tx, rx) = mpsc::channel();
        let rules = [
            Binding::new(false, Modifiers::COMMAND, AnsiR, Action::SetMode(true)),
            Binding::new(true, Modifiers::NONE, AnsiH, Action::Send('h')).repeatable(),
            Binding::new(true, Modifiers::NONE, AnsiL, Action::Send('l')).repeatable(),
            Binding::new(true, Modifiers::NONE, Escape, Action::SetMode(false)),
            Binding::new(false, Modifiers::NONE, CapsLock, Action::Press(Escape)),
        ];
        (
            Bindings::new(rules, KeyMap::new(&[]).unwrap(), tx, false),
            rx,
        )
    }

    #[test]
    fn remapped_keys_match_logical_bindings_but_own_physical_releases() {
        let (tx, rx) = mpsc::channel();
        let rules = [Binding::new((), Modifiers::NONE, AnsiH, Action::Send('h')).repeatable()];
        let map = KeyMap::new(&[(AnsiL, AnsiH)]).unwrap();
        let mut b = Bindings::new(rules, map, tx, false);
        assert!(b.key_down(AnsiL, Modifiers::NONE, false, no_post));
        assert!(b.key_down(AnsiH, Modifiers::NONE, false, no_post));
        assert!(b.key_up(AnsiH));
        assert!(b.key_down(AnsiL, Modifiers::NONE, true, no_post));
        b.recover(false, |code| code == AnsiL.raw());
        assert!(b.key_up(AnsiL));
        assert!(!b.key_up(AnsiH));
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [HotkeyEvent::Command('h'); 3]
        );
    }

    fn no_post(key: KeyCode) -> bool {
        panic!("unexpected synthetic key: {key:?}")
    }

    #[test]
    fn custom_chord_uses_the_first_exact_match() {
        let (tx, rx) = mpsc::channel();
        let chord = Modifiers::CONTROL | Modifiers::OPTION;
        let rules = [
            Binding::new((), chord, UpArrow, Action::Send(42)),
            Binding::new((), chord, UpArrow, Action::Send(99)),
        ];
        let mut b = Bindings::new(rules, KeyMap::new(&[]).unwrap(), tx, false);
        assert!(!b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
        assert!(!b.key_down(UpArrow, Modifiers::CONTROL, false, no_post));
        assert!(!b.key_down(UpArrow, chord | Modifiers::SHIFT, false, no_post));
        assert!(b.key_down(UpArrow, chord, false, no_post));
        assert!(b.key_down(UpArrow, chord, true, no_post));
        assert!(b.key_down(UpArrow, Modifiers::NONE, true, no_post));
        assert!(b.key_up(UpArrow));
        assert_eq!(rx.try_recv(), Ok(HotkeyEvent::Command(42)));
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
    }

    #[test]
    fn holding_the_mode_switch_does_not_trigger_a_binding_in_the_new_mode() {
        let (tx, rx) = mpsc::channel();
        let rules = [
            Binding::new(false, Modifiers::COMMAND, AnsiR, Action::SetMode(true)),
            Binding::new(true, Modifiers::COMMAND, AnsiR, Action::Send(1)).repeatable(),
        ];
        let mut b = Bindings::new(rules, KeyMap::new(&[]).unwrap(), tx, false);
        assert!(b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
        assert!(b.key_down(AnsiR, Modifiers::COMMAND, true, no_post));
        assert!(b.key_up(AnsiR));
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
        assert!(b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
        assert_eq!(rx.try_recv(), Ok(HotkeyEvent::Command(1)));
    }

    #[test]
    fn held_keys_repeat_independently_until_release() {
        let (mut b, rx) = setup();
        assert!(b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
        assert!(b.key_down(AnsiH, Modifiers::NONE, false, no_post));
        assert!(b.key_down(AnsiL, Modifiers::NONE, false, no_post));
        assert!(b.key_down(AnsiH, Modifiers::NONE, true, no_post));
        assert!(b.key_up(AnsiH));
        assert!(!b.key_down(AnsiH, Modifiers::NONE, true, no_post));
        assert!(b.key_down(AnsiL, Modifiers::NONE, true, no_post));
        assert!(b.key_down(AnsiL, Modifiers::NONE, true, no_post));
        assert!(b.key_up(AnsiL));
        for command in ['h', 'l', 'h', 'l', 'l'] {
            assert_eq!(rx.try_recv(), Ok(HotkeyEvent::Command(command)));
        }
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
    }

    #[test]
    fn changed_modifiers_cannot_redirect_or_restart_a_repeat() {
        let (tx, rx) = mpsc::channel();
        let rules = [
            Binding::new((), Modifiers::NONE, AnsiH, Action::Send('h')).repeatable(),
            Binding::new((), Modifiers::SHIFT, AnsiH, Action::Send('H')).repeatable(),
        ];
        let mut b = Bindings::new(rules, KeyMap::new(&[]).unwrap(), tx, false);
        assert!(b.key_down(AnsiH, Modifiers::NONE, false, no_post));
        assert!(b.key_down(AnsiH, Modifiers::SHIFT, true, no_post));
        assert!(b.key_down(AnsiH, Modifiers::NONE, true, no_post));
        assert!(b.key_up(AnsiH));
        assert_eq!(rx.try_recv(), Ok(HotkeyEvent::Command('h')));
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
    }

    #[test]
    fn leaving_and_reentering_a_mode_does_not_restart_a_held_key() {
        let (mut b, rx) = setup();
        assert!(b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
        assert!(b.key_up(AnsiR));
        assert!(b.key_down(AnsiH, Modifiers::NONE, false, no_post));
        assert!(b.key_down(Escape, Modifiers::NONE, false, no_post));
        assert!(b.key_down(AnsiH, Modifiers::NONE, true, no_post));
        assert!(b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
        assert!(b.key_down(AnsiH, Modifiers::NONE, true, no_post));
        assert!(b.key_up(AnsiH));
        assert_eq!(rx.try_recv(), Ok(HotkeyEvent::Command('h')));
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
    }

    #[test]
    fn disconnect_during_repeat_does_not_leak_the_held_key() {
        let (mut b, rx) = setup();
        assert!(b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
        assert!(b.key_down(AnsiH, Modifiers::NONE, false, no_post));
        drop(rx);
        assert!(b.key_down(AnsiH, Modifiers::NONE, true, no_post));
        assert!(b.key_down(AnsiH, Modifiers::NONE, true, no_post));
        assert!(b.key_up(AnsiH));
        assert!(!b.key_down(Escape, Modifiers::NONE, false, no_post));
    }

    #[test]
    fn empty_configuration_passes_keys_and_caps_lock_through() {
        let (tx, _rx) = mpsc::channel();
        let mut b = Bindings::<()>::new::<()>([], KeyMap::new(&[]).unwrap(), tx, false);
        assert!(!b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
        assert!(!b.key_up(AnsiR));
        assert!(!b.key_down(CapsLock, Modifiers::NONE, false, no_post));
    }

    #[test]
    fn modified_keys_do_not_activate_plain_bindings() {
        let (mut b, rx) = setup();
        assert!(!b.key_down(AnsiR, Modifiers::COMMAND | Modifiers::SHIFT, false, no_post));
        assert!(!b.key_down(AnsiH, Modifiers::NONE, false, no_post));
        assert!(b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
        for key in [AnsiH, AnsiL, Escape] {
            assert!(!b.key_down(key, Modifiers::COMMAND, false, no_post));
            assert!(!b.key_up(key));
        }
        assert!(b.key_down(AnsiL, Modifiers::NONE, false, no_post));
        assert_eq!(rx.try_recv(), Ok(HotkeyEvent::Command('l')));
    }

    #[test]
    fn consumed_keys_keep_their_release_after_a_mode_change() {
        let (mut b, rx) = setup();
        assert!(b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
        assert!(b.key_down(AnsiH, Modifiers::NONE, false, no_post));
        assert!(b.key_down(Escape, Modifiers::NONE, false, no_post));
        assert!(b.key_down(AnsiH, Modifiers::SHIFT, true, no_post));
        for key in [AnsiR, AnsiH, Escape] {
            assert!(b.key_up(key));
            assert!(!b.key_up(key));
        }
        assert_eq!(rx.try_recv(), Ok(HotkeyEvent::Command('h')));
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
        assert!(!b.key_down(AnsiH, Modifiers::NONE, false, no_post));
    }

    #[test]
    fn fresh_press_recovers_from_a_missed_release() {
        let (mut b, _rx) = setup();
        assert!(b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
        assert!(b.key_down(AnsiH, Modifiers::NONE, false, no_post));
        b.reset_mode();
        assert!(!b.key_down(AnsiH, Modifiers::NONE, false, no_post));
        assert!(!b.key_down(AnsiH, Modifiers::NONE, true, no_post));
        assert!(!b.key_up(AnsiH));
    }

    #[test]
    fn disconnect_passes_new_presses_but_finishes_consumed_keys() {
        let (mut b, rx) = setup();
        assert!(!b.key_down(AnsiL, Modifiers::NONE, false, no_post));
        assert!(b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
        assert!(!b.key_down(AnsiL, Modifiers::NONE, true, no_post));
        assert!(!b.key_up(AnsiL));
        drop(rx);
        assert!(!b.key_down(AnsiL, Modifiers::NONE, false, no_post));
        assert!(!b.key_up(AnsiL));
        assert!(b.key_up(AnsiR));
        b.reset_mode();
        assert!(!b.key_down(Escape, Modifiers::NONE, false, no_post));
        assert!(!b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
        assert!(!b.key_down(CapsLock, Modifiers::NONE, false, no_post));
    }

    #[test]
    fn recovery_keeps_only_held_keys_and_resets_mode_and_caps_state() {
        let (mut b, rx) = setup();
        assert!(b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
        assert!(b.key_down(AnsiH, Modifiers::NONE, false, no_post));
        b.recover(true, |code| code == AnsiH.raw());
        assert!(!b.key_up(AnsiR));
        assert!(b.key_down(AnsiH, Modifiers::NONE, true, no_post));
        assert_eq!(rx.try_recv(), Ok(HotkeyEvent::Command('h')));
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
        assert!(b.key_up(AnsiH));
        assert!(!b.key_down(AnsiL, Modifiers::NONE, false, no_post));
        assert!(!b.caps_lock_changed(true));
    }

    #[test]
    fn disabling_notifies_once_and_does_not_restart() {
        let (mut b, rx) = setup();
        b.disable();
        b.disable();
        assert_eq!(rx.try_recv(), Ok(HotkeyEvent::TapDisabled));
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
        assert!(!b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
    }

    #[test]
    fn caps_lock_matches_only_the_configured_mode_and_modifiers() {
        let (mut b, _rx) = setup();
        assert!(b.caps_lock_changed(true));
        assert!(b.key_down(CapsLock, Modifiers::NONE, false, |key| key == Escape));
        assert!(!b.caps_lock_changed(true));
        assert!(b.caps_lock_changed(false));
        assert!(!b.key_down(CapsLock, Modifiers::COMMAND, false, no_post));
        assert!(b.key_down(AnsiR, Modifiers::COMMAND, false, no_post));
        assert!(!b.key_down(CapsLock, Modifiers::NONE, false, no_post));
    }

    #[test]
    fn failed_synthetic_press_passes_the_original_key_pair_through() {
        let (tx, _rx) = mpsc::channel();
        let rules = [Binding::new((), Modifiers::NONE, AnsiH, Action::Press(AnsiL)).repeatable()];
        let mut b = Bindings::<()>::new(rules, KeyMap::new(&[]).unwrap(), tx, false);
        assert!(!b.key_down(AnsiH, Modifiers::NONE, false, |_| false));
        assert!(!b.key_up(AnsiH));
        assert!(b.key_down(AnsiH, Modifiers::NONE, false, |key| key == AnsiL));
        let mut posted = None;
        assert!(b.key_down(AnsiH, Modifiers::NONE, true, |key| {
            posted = Some(key);
            true
        }));
        assert_eq!(posted, Some(AnsiL));
        assert!(b.key_down(AnsiH, Modifiers::NONE, true, |_| false));
        assert!(b.key_down(AnsiH, Modifiers::NONE, true, no_post));
        assert!(b.key_up(AnsiH));
    }
}
