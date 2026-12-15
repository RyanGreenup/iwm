use std::sync::mpsc::Sender;

use crate::KeyCode;

/// A resize request or a notification from the keyboard tap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HotkeyCommand {
    ResizeLeft,
    ResizeRight,
    /// The user disabled the tap or macOS could not restart it after a timeout.
    TapDisabled,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Modifiers {
    None,
    Command,
    Other,
}

#[derive(Debug, Eq, PartialEq)]
enum Mode {
    Normal,
    Resize,
    Disabled,
}

#[derive(Debug)]
struct Bindings {
    mode: Mode,
    commands: Sender<HotkeyCommand>,
    consumed: u128,
    caps_lock_on: bool,
}

impl Bindings {
    fn new(commands: Sender<HotkeyCommand>, caps_lock_on: bool) -> Self {
        Self {
            mode: Mode::Normal,
            commands,
            consumed: 0,
            caps_lock_on,
        }
    }

    fn key_down(&mut self, key: KeyCode, modifiers: Modifiers, repeat: bool) -> bool {
        let bit = 1_u128 << key.raw();
        if repeat {
            return self.consumed & bit != 0;
        }
        // A fresh press supersedes a release that the tap missed.
        self.consumed &= !bit;

        let command = match (&self.mode, key, modifiers) {
            (Mode::Normal, KeyCode::AnsiR, Modifiers::Command) => {
                self.mode = Mode::Resize;
                None
            }
            (Mode::Resize, KeyCode::Escape, Modifiers::None) => {
                self.mode = Mode::Normal;
                None
            }
            (Mode::Resize, KeyCode::AnsiH, Modifiers::None) => Some(HotkeyCommand::ResizeLeft),
            (Mode::Resize, KeyCode::AnsiL, Modifiers::None) => Some(HotkeyCommand::ResizeRight),
            _ => return false,
        };
        if command.is_some_and(|command| self.commands.send(command).is_err()) {
            self.mode = Mode::Disabled;
            return false;
        }

        self.consumed |= bit;
        true
    }

    fn key_up(&mut self, key: KeyCode) -> bool {
        let bit = 1_u128 << key.raw();
        let was_consumed = self.consumed & bit != 0;
        self.consumed &= !bit;
        was_consumed
    }

    fn caps_lock_changed(&mut self, is_on: bool, modifiers: Modifiers) -> bool {
        let was_on = std::mem::replace(&mut self.caps_lock_on, is_on);
        was_on != is_on && self.mode == Mode::Normal && modifiers == Modifiers::None
    }

    fn cancel_resize(&mut self) {
        if self.mode == Mode::Resize {
            self.mode = Mode::Normal;
        }
    }

    fn recover(&mut self, caps_lock_on: bool, held: impl Fn(u16) -> bool) {
        self.cancel_resize();
        self.caps_lock_on = caps_lock_on;
        // Ask macOS only about keys whose down event we suppressed.
        for code in 0..128 {
            let bit = 1_u128 << code;
            if self.consumed & bit != 0 && !held(code) {
                self.consumed &= !bit;
            }
        }
    }

    fn disable(&mut self) {
        if self.mode != Mode::Disabled {
            self.mode = Mode::Disabled;
            let _ = self.commands.send(HotkeyCommand::TapDisabled);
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

    use objc2_application_services::AXIsProcessTrusted;
    use objc2_core_foundation::{CFMachPort, CFRetained, CFRunLoop, kCFRunLoopCommonModes};
    use objc2_core_graphics::{
        CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID,
        CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType,
    };
    use thiserror::Error;

    use super::{Bindings, HotkeyCommand, Mode, Modifiers};
    use crate::KeyCode;

    const EVENT_MASK: u64 = (1 << CGEventType::KeyDown.0)
        | (1 << CGEventType::KeyUp.0)
        | (1 << CGEventType::FlagsChanged.0);

    /// Why the session event tap could not start.
    #[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
    pub enum HotkeyTapError {
        #[error("enable Accessibility access for this app in System Settings")]
        AccessibilityDenied,
        #[error("the current thread has no Core Foundation run loop")]
        NoCurrentRunLoop,
        #[error("macOS could not start the keyboard event tap")]
        CreateTap,
        #[error("could not create the keyboard event tap's run-loop source")]
        CreateRunLoopSource,
    }

    #[derive(Debug)]
    struct Context {
        bindings: RefCell<Bindings>,
        port: OnceCell<CFRetained<CFMachPort>>,
    }

    /// An active session keyboard tap. Dropping it stops filtering events.
    #[must_use = "keep the guard alive while the keyboard tap is in use"]
    #[derive(Debug)]
    pub struct HotkeyTap {
        context: Rc<Context>,
    }

    impl HotkeyTap {
        /// Install a global keyboard tap. Keep the guard and run this thread's run loop.
        ///
        /// Command+R enters resize mode. Plain H and L send one request per press.
        /// Plain Escape exits resize mode. Extra shortcut modifiers pass through.
        /// The tap suppresses repeats and releases for keys it consumed.
        ///
        /// In normal mode, an unmodified Caps Lock change sends Escape.
        /// This does not turn off the system's Caps Lock setting.
        ///
        /// A failed send stops interception of new presses. If the user disables the tap,
        /// the receiver gets [`HotkeyCommand::TapDisabled`]. Only timeouts trigger a restart.
        ///
        /// # Errors
        ///
        /// Installation requires Accessibility access, a run loop and an active Quartz tap.
        pub fn install(commands: Sender<HotkeyCommand>) -> Result<Self, HotkeyTapError> {
            // SAFETY: This query takes no pointers and reads the current process's trust status.
            if !unsafe { AXIsProcessTrusted() } {
                return Err(HotkeyTapError::AccessibilityDenied);
            }
            let run_loop = CFRunLoop::current().ok_or(HotkeyTapError::NoCurrentRunLoop)?;
            let context = Rc::new(Context {
                bindings: RefCell::new(Bindings::new(commands, caps_lock_on())),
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
                    Some(filter),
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

        /// Exit resize mode, for example when the focused application changes.
        pub fn cancel_resize(&self) {
            self.context.bindings.borrow_mut().cancel_resize();
        }

        /// Return whether the tap can intercept new shortcuts.
        #[must_use]
        pub fn is_enabled(&self) -> bool {
            self.context.bindings.borrow().mode != Mode::Disabled
                && self
                    .context
                    .port
                    .get()
                    .is_some_and(|port| CGEvent::tap_is_enabled(port))
        }
    }

    impl Drop for HotkeyTap {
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
        let shortcuts = flags
            & (CGEventFlags::MaskCommand
                | CGEventFlags::MaskControl
                | CGEventFlags::MaskAlternate
                | CGEventFlags::MaskShift
                | CGEventFlags::MaskSecondaryFn);
        if shortcuts.is_empty() {
            Modifiers::None
        } else if shortcuts == CGEventFlags::MaskCommand {
            Modifiers::Command
        } else {
            Modifiers::Other
        }
    }

    unsafe extern "C-unwind" fn filter(
        proxy: CGEventTapProxy,
        kind: CGEventType,
        event: NonNull<CGEvent>,
        user_info: *mut c_void,
    ) -> *mut CGEvent {
        // SAFETY: `install` passes a live Context on this run-loop thread.
        let context = unsafe { &*user_info.cast::<Context>() };
        let Ok(mut bindings) = context.bindings.try_borrow_mut() else {
            return event.as_ptr();
        };
        match kind {
            CGEventType::TapDisabledByUserInput => {
                bindings.disable();
                return event.as_ptr();
            }
            CGEventType::TapDisabledByTimeout => {
                if bindings.mode == Mode::Disabled {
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
        let Some(code) = u16::try_from(code).ok().and_then(KeyCode::from_raw) else {
            return event.as_ptr();
        };
        let consumed = if kind == CGEventType::FlagsChanged {
            if code != KeyCode::CapsLock {
                return event.as_ptr();
            }
            let flags = CGEvent::flags(input);
            let replace = bindings.caps_lock_changed(
                flags.contains(CGEventFlags::MaskAlphaShift),
                modifiers(flags),
            );
            drop(bindings);
            replace && post_escape(proxy)
        } else if kind == CGEventType::KeyUp {
            bindings.key_up(code)
        } else {
            let modifiers = modifiers(CGEvent::flags(input));
            let repeat =
                CGEvent::integer_value_field(input, CGEventField::KeyboardEventAutorepeat) != 0;
            bindings.key_down(code, modifiers, repeat)
        };

        if consumed {
            ptr::null_mut()
        } else {
            event.as_ptr()
        }
    }

    fn post_escape(proxy: CGEventTapProxy) -> bool {
        let key = KeyCode::Escape.raw();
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

    use super::{Bindings, HotkeyCommand, Modifiers};
    use crate::KeyCode;

    fn setup() -> (Bindings, mpsc::Receiver<HotkeyCommand>) {
        let (tx, rx) = mpsc::channel();
        (Bindings::new(tx, false), rx)
    }

    #[test]
    fn only_exact_shortcuts_are_consumed() {
        let (mut bindings, rx) = setup();
        for modifiers in [Modifiers::None, Modifiers::Other] {
            assert!(!bindings.key_down(KeyCode::AnsiR, modifiers, false));
            assert!(!bindings.key_up(KeyCode::AnsiR));
        }
        assert!(bindings.key_down(KeyCode::AnsiR, Modifiers::Command, false));
        for key in [KeyCode::AnsiH, KeyCode::AnsiL, KeyCode::Escape] {
            for modifiers in [Modifiers::Command, Modifiers::Other] {
                assert!(!bindings.key_down(key, modifiers, false));
                assert!(!bindings.key_up(key));
            }
        }
        assert!(!bindings.key_down(KeyCode::UpArrow, Modifiers::None, false));
        assert!(!bindings.key_up(KeyCode::UpArrow));
        assert!(bindings.key_down(KeyCode::AnsiL, Modifiers::None, false));
        assert_eq!(rx.try_recv(), Ok(HotkeyCommand::ResizeRight));
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
    }

    #[test]
    fn consumed_keys_keep_their_release_even_after_leaving_resize_mode() {
        let (mut bindings, rx) = setup();
        assert!(bindings.key_down(KeyCode::AnsiR, Modifiers::Command, false));
        assert!(bindings.key_down(KeyCode::AnsiH, Modifiers::None, false));
        assert!(bindings.key_down(KeyCode::Escape, Modifiers::None, false));
        assert!(bindings.key_down(KeyCode::AnsiH, Modifiers::Other, true));
        for key in [KeyCode::AnsiR, KeyCode::AnsiH, KeyCode::Escape] {
            assert!(bindings.key_up(key));
            assert!(!bindings.key_up(key));
        }
        assert_eq!(rx.try_recv(), Ok(HotkeyCommand::ResizeLeft));
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
        assert!(!bindings.key_down(KeyCode::AnsiH, Modifiers::None, false));
    }

    #[test]
    fn fresh_press_recovers_from_a_missed_release() {
        let (mut bindings, _rx) = setup();
        assert!(bindings.key_down(KeyCode::AnsiR, Modifiers::Command, false));
        assert!(bindings.key_down(KeyCode::AnsiH, Modifiers::None, false));
        bindings.cancel_resize();
        assert!(!bindings.key_down(KeyCode::AnsiH, Modifiers::None, false));
        assert!(!bindings.key_down(KeyCode::AnsiH, Modifiers::None, true));
        assert!(!bindings.key_up(KeyCode::AnsiH));
    }

    #[test]
    fn disconnect_passes_new_presses_but_finishes_consumed_keys() {
        let (mut bindings, rx) = setup();
        assert!(!bindings.key_down(KeyCode::AnsiL, Modifiers::None, false));
        assert!(bindings.key_down(KeyCode::AnsiR, Modifiers::Command, false));
        assert!(!bindings.key_down(KeyCode::AnsiL, Modifiers::None, true));
        assert!(!bindings.key_up(KeyCode::AnsiL));
        drop(rx);
        assert!(!bindings.key_down(KeyCode::AnsiL, Modifiers::None, false));
        assert!(!bindings.key_up(KeyCode::AnsiL));
        assert!(bindings.key_up(KeyCode::AnsiR));
        bindings.cancel_resize();
        assert!(!bindings.key_down(KeyCode::Escape, Modifiers::None, false));
        assert!(!bindings.key_down(KeyCode::AnsiR, Modifiers::Command, false));
        assert!(!bindings.caps_lock_changed(true, Modifiers::None));
    }

    #[test]
    fn recovery_keeps_only_held_keys_and_resets_resize_and_caps_state() {
        let (mut bindings, _rx) = setup();
        assert!(bindings.key_down(KeyCode::AnsiR, Modifiers::Command, false));
        assert!(bindings.key_down(KeyCode::AnsiH, Modifiers::None, false));
        bindings.recover(true, |code| code == KeyCode::AnsiH.raw());
        assert!(!bindings.key_up(KeyCode::AnsiR));
        assert!(bindings.key_down(KeyCode::AnsiH, Modifiers::None, true));
        assert!(bindings.key_up(KeyCode::AnsiH));
        assert!(!bindings.key_down(KeyCode::AnsiL, Modifiers::None, false));
        assert!(!bindings.caps_lock_changed(true, Modifiers::None));
    }

    #[test]
    fn disabling_notifies_once_and_does_not_restart() {
        let (mut bindings, rx) = setup();
        bindings.disable();
        bindings.disable();
        assert_eq!(rx.try_recv(), Ok(HotkeyCommand::TapDisabled));
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
        assert!(!bindings.key_down(KeyCode::AnsiR, Modifiers::Command, false));
    }

    #[test]
    fn caps_lock_only_replaces_plain_latch_changes_in_normal_mode() {
        let (mut bindings, _rx) = setup();
        assert!(bindings.caps_lock_changed(true, Modifiers::None));
        assert!(!bindings.caps_lock_changed(true, Modifiers::None));
        assert!(!bindings.caps_lock_changed(false, Modifiers::Command));
        assert!(!bindings.caps_lock_changed(false, Modifiers::None));
        assert!(bindings.key_down(KeyCode::AnsiR, Modifiers::Command, false));
        assert!(!bindings.caps_lock_changed(true, Modifiers::None));
        assert!(bindings.key_down(KeyCode::Escape, Modifiers::None, false));
        assert!(!bindings.caps_lock_changed(true, Modifiers::None));
        assert!(bindings.caps_lock_changed(false, Modifiers::None));
    }
}
