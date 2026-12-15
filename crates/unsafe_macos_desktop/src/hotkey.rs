/// A window action requested by a hotkey.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HotkeyCommand {
    ResizeLeft,
    ResizeRight,
}

// Dense slots for consumed presses, independent of macOS virtual keycode values.
#[derive(Clone, Copy)]
#[repr(u8)]
enum Key {
    H,
    R,
    L,
    Escape,
}

impl Key {
    #[cfg(target_os = "macos")]
    fn from_keycode(code: crate::KeyCode) -> Option<Self> {
        use crate::KeyCode;

        match code {
            KeyCode::AnsiH => Some(Self::H),
            KeyCode::AnsiR => Some(Self::R),
            KeyCode::AnsiL => Some(Self::L),
            KeyCode::Escape => Some(Self::Escape),
            _ => None,
        }
    }

    fn bit(self) -> u64 {
        1 << self as u8
    }
}

#[derive(Debug, Default)]
enum Mode {
    #[default]
    Normal,
    Resize,
}

#[derive(Debug, Default)]
struct Bindings {
    mode: Mode,
    consumed: u64,
    caps_lock_on: bool,
}

impl Bindings {
    fn key_down(
        &mut self,
        key: Key,
        command_held: bool,
        repeat: bool,
        emit: impl FnOnce(HotkeyCommand) -> bool,
    ) -> bool {
        let bit = key.bit();
        if self.consumed & bit != 0 {
            return true;
        }
        if repeat {
            return false;
        }

        let command = match (&self.mode, key) {
            (Mode::Normal, Key::R) if command_held => {
                self.mode = Mode::Resize;
                None
            }
            (Mode::Resize, Key::Escape) => {
                self.mode = Mode::Normal;
                None
            }
            (Mode::Resize, Key::H) => Some(HotkeyCommand::ResizeLeft),
            (Mode::Resize, Key::L) => Some(HotkeyCommand::ResizeRight),
            _ => return false,
        };
        if command.is_some_and(|command| !emit(command)) {
            return false;
        }

        self.consumed |= bit;
        true
    }

    fn key_up(&mut self, key: Key) -> bool {
        let bit = key.bit();
        let was_consumed = self.consumed & bit != 0;
        self.consumed &= !bit;
        was_consumed
    }

    fn caps_lock_changed(&mut self, is_on: bool) -> bool {
        let was_on = std::mem::replace(&mut self.caps_lock_on, is_on);
        was_on != is_on && matches!(self.mode, Mode::Normal)
    }
}

#[cfg(target_os = "macos")]
pub use native::{HotkeyTap, HotkeyTapError};

#[cfg(target_os = "macos")]
mod native {
    use std::cell::{OnceCell, RefCell};
    use std::ffi::c_void;
    use std::fmt;
    use std::ptr::{self, NonNull};
    use std::rc::Rc;
    use std::sync::mpsc::Sender;

    use objc2_core_foundation::{
        CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, kCFRunLoopCommonModes,
    };
    use objc2_core_graphics::{
        CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID,
        CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType,
    };

    use super::{Bindings, HotkeyCommand, Key};
    use crate::KeyCode;

    const EVENT_MASK: u64 = (1 << CGEventType::KeyDown.0)
        | (1 << CGEventType::KeyUp.0)
        | (1 << CGEventType::FlagsChanged.0);

    /// Why the session event tap could not start.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum HotkeyTapError {
        NoCurrentRunLoop,
        CreateTap,
        CreateRunLoopSource,
    }

    impl fmt::Display for HotkeyTapError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(match self {
                Self::NoCurrentRunLoop => "the current thread has no Core Foundation run loop",
                Self::CreateTap => {
                    "could not create the keyboard event tap; check Accessibility access"
                }
                Self::CreateRunLoopSource => {
                    "could not create the keyboard event tap's run-loop source"
                }
            })
        }
    }

    impl std::error::Error for HotkeyTapError {}

    #[derive(Debug)]
    struct Context {
        bindings: RefCell<Bindings>,
        commands: Sender<HotkeyCommand>,
        port: OnceCell<CFRetained<CFMachPort>>,
    }

    /// An active session keyboard tap. Dropping it stops filtering events.
    #[derive(Debug)]
    pub struct HotkeyTap {
        source: CFRetained<CFRunLoopSource>,
        _context: Rc<Context>,
    }

    impl HotkeyTap {
        /// Install on the current thread's run loop. The caller must drive that run loop.
        ///
        /// Resize commands go to `commands`; no window action runs inside the tap.
        ///
        /// # Errors
        ///
        /// Returns an error if the run loop is unavailable or macOS cannot create the tap or source.
        pub fn install(commands: Sender<HotkeyCommand>) -> Result<Self, HotkeyTapError> {
            let run_loop = CFRunLoop::current().ok_or(HotkeyTapError::NoCurrentRunLoop)?;
            let context = Rc::new(Context {
                bindings: RefCell::new(initial_bindings()),
                commands,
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
            let source = CFMachPort::new_run_loop_source(None, Some(&port), 0)
                .ok_or(HotkeyTapError::CreateRunLoopSource)?;
            context.port.get_or_init(|| port);
            // SAFETY: Core Foundation exports a valid run-loop mode constant.
            run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
            Ok(Self {
                source,
                _context: context,
            })
        }
    }

    impl Drop for HotkeyTap {
        fn drop(&mut self) {
            self.source.invalidate();
        }
    }

    fn initial_bindings() -> Bindings {
        Bindings {
            caps_lock_on: CGEventSource::flags_state(CGEventSourceStateID::CombinedSessionState)
                .contains(CGEventFlags::MaskAlphaShift),
            ..Bindings::default()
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
            CGEventType::TapDisabledByTimeout => {
                *bindings = initial_bindings();
                drop(bindings);
                if let Some(port) = context.port.get() {
                    CGEvent::tap_enable(port, true);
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
            let replace = bindings.caps_lock_changed(flags.contains(CGEventFlags::MaskAlphaShift));
            drop(bindings);
            // This replaces the delivered event, not the keyboard's Caps Lock latch.
            replace && post_escape(proxy, flags - CGEventFlags::MaskAlphaShift)
        } else if let Some(key) = Key::from_keycode(code) {
            if kind == CGEventType::KeyUp {
                bindings.key_up(key)
            } else {
                let command_held = CGEvent::flags(input).contains(CGEventFlags::MaskCommand);
                let repeat =
                    CGEvent::integer_value_field(input, CGEventField::KeyboardEventAutorepeat) != 0;
                bindings.key_down(key, command_held, repeat, |command| {
                    context.commands.send(command).is_ok()
                })
            }
        } else {
            false
        };

        if consumed {
            ptr::null_mut()
        } else {
            event.as_ptr()
        }
    }

    fn post_escape(proxy: CGEventTapProxy, flags: CGEventFlags) -> bool {
        let key = KeyCode::Escape.raw();
        let (Some(down), Some(up)) = (
            CGEvent::new_keyboard_event(None, key, true),
            CGEvent::new_keyboard_event(None, key, false),
        ) else {
            return false;
        };
        CGEvent::set_flags(Some(&down), flags);
        CGEvent::set_flags(Some(&up), flags);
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
    use super::{Bindings, HotkeyCommand, Key};

    #[test]
    fn consumed_keys_keep_their_release_even_after_leaving_resize_mode() {
        let mut bindings = Bindings::default();
        let send_nothing = |command| panic!("unexpected command: {command:?}");
        assert!(!bindings.key_down(Key::R, false, false, send_nothing));
        assert!(!bindings.key_up(Key::R));
        assert!(bindings.key_down(Key::R, true, false, send_nothing));
        assert!(bindings.key_down(Key::H, false, false, |command| {
            assert_eq!(command, HotkeyCommand::ResizeLeft);
            true
        }));
        assert!(bindings.key_down(Key::Escape, false, false, send_nothing));
        assert!(bindings.key_down(Key::H, false, true, send_nothing));
        for key in [Key::R, Key::H, Key::Escape] {
            assert!(bindings.key_up(key));
        }
        assert!(!bindings.key_down(Key::H, false, false, send_nothing));
    }

    #[test]
    fn repeats_of_passed_keys_and_undeliverable_commands_pass_through() {
        let mut bindings = Bindings::default();
        let send_nothing = |command| panic!("unexpected command: {command:?}");
        assert!(!bindings.key_down(Key::L, false, false, send_nothing));
        assert!(bindings.key_down(Key::R, true, false, send_nothing));
        assert!(!bindings.key_down(Key::L, false, true, send_nothing));
        assert!(!bindings.key_up(Key::L));
        assert!(!bindings.key_down(Key::L, false, false, |command| {
            assert_eq!(command, HotkeyCommand::ResizeRight);
            false
        }));
        assert!(!bindings.key_up(Key::L));
    }

    #[test]
    fn caps_lock_only_replaces_latch_changes_in_normal_mode() {
        let mut bindings = Bindings::default();
        assert!(bindings.caps_lock_changed(true));
        assert!(!bindings.caps_lock_changed(true));
        assert!(bindings.key_down(Key::R, true, false, |_| false));
        assert!(!bindings.caps_lock_changed(false));
        assert!(bindings.key_down(Key::Escape, false, false, |_| false));
        assert!(!bindings.caps_lock_changed(false));
        assert!(bindings.caps_lock_changed(true));
    }
}
