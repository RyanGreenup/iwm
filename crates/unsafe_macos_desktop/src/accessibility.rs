//! AX copy functions transfer one retain. Check each value's CF type before use:
//! a batch can contain `CFNull` or `AXError` values instead of the requested attributes.

use std::ptr::{self, NonNull};

use objc2_application_services::{
    AXCopyMultipleAttributeOptions, AXError, AXIsProcessTrustedWithOptions, AXUIElement, AXValue,
    AXValueType, kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFRetained, CFString, CFType, CGPoint, CGSize, ConcreteType,
};
use objc2_foundation::{NSString, ns_string};

use crate::{Rect, Window, WindowAction, WindowCapabilities as Caps, WindowId};

/// Ask macOS to prompt for Accessibility access if needed. The result is the
/// current permission, not the user's eventual response to the prompt.
pub fn request_accessibility() -> bool {
    // SAFETY: The public AX option takes a CFString key and a CFBoolean value.
    unsafe {
        let options =
            CFDictionary::from_slices(&[kAXTrustedCheckOptionPrompt], &[CFBoolean::new(true)]);
        AXIsProcessTrustedWithOptions(Some(options.as_opaque()))
    }
}

fn check(status: AXError) -> Result<(), AXError> {
    if status == AXError::Success {
        Ok(())
    } else {
        Err(status)
    }
}

fn copy_array(
    copy: impl FnOnce(NonNull<*const CFArray>) -> AXError,
) -> Result<CFRetained<CFArray>, AXError> {
    let mut result = ptr::null();
    check(copy(NonNull::from(&mut result)))?;
    let array = NonNull::new(result.cast_mut()).ok_or(AXError::NoValue)?;
    // SAFETY: Only AX Copy functions supply this output, always at +1 on success.
    Ok(unsafe { CFRetained::from_raw(array) })
}

fn objects(array: &CFArray) -> &CFArray<CFType> {
    // SAFETY: AX returns arrays of retained Core Foundation objects.
    unsafe { array.cast_unchecked() }
}

struct Value(Option<CFRetained<CFType>>);

impl Value {
    fn get<T: ConcreteType>(&self) -> Option<&T> {
        self.0.as_deref()?.downcast_ref()
    }

    fn text(&self) -> Option<String> {
        self.get::<CFString>().map(ToString::to_string)
    }

    fn boolean(&self) -> Option<bool> {
        self.get::<CFBoolean>().map(CFBoolean::as_bool)
    }
}

fn read<const N: usize>(
    element: &AXUIElement,
    names: [&NSString; N],
) -> Result<[Value; N], AXError> {
    let keys = CFArray::<CFString>::from_objects(&names.map(AsRef::as_ref));
    // SAFETY: keys contains only strings; copy_array provides a valid out pointer.
    let values = copy_array(|out| unsafe {
        element.copy_multiple_attribute_values(
            keys.as_opaque(),
            AXCopyMultipleAttributeOptions::empty(),
            out,
        )
    })?;
    Ok(std::array::from_fn(|i| Value(objects(&values).get(i))))
}

fn names(copy: impl FnOnce(NonNull<*const CFArray>) -> AXError) -> Result<Vec<String>, AXError> {
    let array = copy_array(copy)?;
    Ok(objects(&array)
        .iter()
        .filter_map(|v| v.downcast_ref::<CFString>().map(ToString::to_string))
        .collect())
}

/// Names reported by this individual window, including app-specific attributes.
#[derive(Debug)]
pub struct WindowInterface {
    pub attributes: Vec<String>,
    pub parameterized_attributes: Vec<String>,
    pub actions: Vec<String>,
}

pub(crate) fn interface(element: &AXUIElement) -> Result<WindowInterface, AXError> {
    // SAFETY: names supplies valid out pointers for these three AX Copy calls.
    unsafe {
        Ok(WindowInterface {
            attributes: names(|out| element.copy_attribute_names(out))?,
            parameterized_attributes: names(|out| element.copy_parameterized_attribute_names(out))?,
            actions: names(|out| element.copy_action_names(out))?,
        })
    }
}

type Element = CFRetained<AXUIElement>;

pub(crate) fn application(pid: i32) -> Element {
    // SAFETY: The PID is from a running application. AX reports a race with exit as an error.
    unsafe { AXUIElement::new_application(pid) }
}

pub(crate) struct ApplicationWindows {
    pub(crate) windows: Vec<Element>,
    pub(crate) focused: Option<Element>,
    pub(crate) hidden: Option<bool>,
}

pub(crate) fn windows(app: &AXUIElement) -> Result<ApplicationWindows, AXError> {
    let [list, focused, hidden] = read(
        app,
        [
            ns_string!("AXWindows"),
            ns_string!("AXFocusedWindow"),
            ns_string!("AXHidden"),
        ],
    )?;
    let list = list.get::<CFArray>().ok_or(AXError::NoValue)?;
    Ok(ApplicationWindows {
        windows: objects(list)
            .iter()
            .filter_map(|v| v.downcast().ok())
            .collect(),
        focused: focused.0.and_then(|v| v.downcast().ok()),
        hidden: hidden.boolean(),
    })
}

fn frame(position: &Value, size: &Value) -> Option<Rect> {
    let mut point = CGPoint::ZERO;
    let mut dimensions = CGSize::ZERO;
    // SAFETY: Each output has the requested AXValue type. Mismatches return false.
    unsafe {
        if !position
            .get::<AXValue>()?
            .value(AXValueType::CGPoint, NonNull::from(&mut point).cast())
            || !size
                .get::<AXValue>()?
                .value(AXValueType::CGSize, NonNull::from(&mut dimensions).cast())
        {
            return None;
        }
    }
    Some(Rect {
        x: point.x,
        y: point.y,
        width: dimensions.width,
        height: dimensions.height,
    })
}

pub(crate) fn window_frame(element: &AXUIElement) -> Result<Option<Rect>, AXError> {
    let [position, size] = read(element, [ns_string!("AXPosition"), ns_string!("AXSize")])?;
    Ok(frame(&position, &size))
}

fn settable(element: &AXUIElement, key: &NSString) -> Result<bool, AXError> {
    let mut result = 0;
    // SAFETY: result is writable for the duration of the call.
    let status = unsafe { element.is_attribute_settable(key.as_ref(), NonNull::from(&mut result)) };
    if status == AXError::AttributeUnsupported {
        return Ok(false);
    }
    check(status)?;
    Ok(result != 0)
}

fn supports(element: &AXUIElement, action: &NSString) -> bool {
    // SAFETY: copy_array supplies the out pointer. AX action names are CF strings.
    let actions = copy_array(|out| unsafe { element.copy_action_names(out) });
    let name: &CFString = action.as_ref();
    actions.is_ok_and(|array| {
        objects(&array)
            .iter()
            .any(|v| v.downcast_ref::<CFString>() == Some(name))
    })
}

fn pressable(button: &Value) -> bool {
    let Some(button) = button.get::<AXUIElement>() else {
        return false;
    };
    read(button, [ns_string!("AXEnabled")]).is_ok_and(|[enabled]| enabled.boolean() == Some(true))
        && supports(button, ns_string!("AXPress"))
}

pub(crate) fn window(
    element: &AXUIElement,
    id: WindowId,
    pid: i32,
    focused: Option<bool>,
    app_focused: Option<bool>,
) -> Result<Window, AXError> {
    let [
        title,
        identifier,
        role,
        subrole,
        role_description,
        description,
        help,
        document,
        filename,
        edited,
        position,
        size,
        main,
        minimized,
        modal,
        enabled,
        busy,
        close,
        zoom,
        fullscreen,
        minimize,
    ] = read(
        element,
        [
            ns_string!("AXTitle"),
            ns_string!("AXIdentifier"),
            ns_string!("AXRole"),
            ns_string!("AXSubrole"),
            ns_string!("AXRoleDescription"),
            ns_string!("AXDescription"),
            ns_string!("AXHelp"),
            ns_string!("AXDocument"),
            ns_string!("AXFilename"),
            ns_string!("AXEdited"),
            ns_string!("AXPosition"),
            ns_string!("AXSize"),
            ns_string!("AXMain"),
            ns_string!("AXMinimized"),
            ns_string!("AXModal"),
            ns_string!("AXEnabled"),
            ns_string!("AXElementBusy"),
            ns_string!("AXCloseButton"),
            ns_string!("AXZoomButton"),
            ns_string!("AXFullScreenButton"),
            ns_string!("AXMinimizeButton"),
        ],
    )?;
    let mut capabilities = Caps::empty();
    let writable = |key| settable(element, key).unwrap_or(false);
    capabilities.set(Caps::MOVE, writable(ns_string!("AXPosition")));
    capabilities.set(Caps::RESIZE, writable(ns_string!("AXSize")));
    capabilities.set(
        Caps::MINIMIZE,
        writable(ns_string!("AXMinimized")) || pressable(&minimize),
    );
    capabilities.set(Caps::CLOSE, pressable(&close));
    capabilities.set(Caps::ZOOM, pressable(&zoom));
    capabilities.set(Caps::FULLSCREEN, pressable(&fullscreen));
    capabilities.set(Caps::RAISE, supports(element, ns_string!("AXRaise")));
    Ok(Window {
        id,
        pid,
        title: title.text(),
        identifier: identifier.text(),
        role: role.text(),
        subrole: subrole.text(),
        role_description: role_description.text(),
        description: description.text(),
        help: help.text(),
        document: document.text(),
        filename: filename.text(),
        edited: edited.boolean(),
        frame: frame(&position, &size),
        main: main.boolean(),
        focused,
        app_focused,
        minimized: minimized.boolean(),
        modal: modal.boolean(),
        enabled: enabled.boolean(),
        busy: busy.boolean(),
        capabilities,
        quartz: None,
    })
}

/// Read what changes during a window's life in one request and keep the rest of `known`.
///
/// Returns `None` if the subrole or the minimized state changed. Apps report other
/// capabilities for a minimized window, so the caller reads the window in full again.
pub(crate) fn refresh(element: &AXUIElement, known: &Window) -> Result<Option<Window>, AXError> {
    let [title, subrole, position, size, main, minimized] = read(
        element,
        [
            ns_string!("AXTitle"),
            ns_string!("AXSubrole"),
            ns_string!("AXPosition"),
            ns_string!("AXSize"),
            ns_string!("AXMain"),
            ns_string!("AXMinimized"),
        ],
    )?;
    if subrole.text() != known.subrole || minimized.boolean() != known.minimized {
        return Ok(None);
    }
    Ok(Some(Window {
        title: title.text(),
        frame: frame(&position, &size),
        main: main.boolean(),
        quartz: None,
        ..known.clone()
    }))
}

pub(crate) fn minimized(element: &AXUIElement) -> Result<Option<bool>, AXError> {
    let [value] = read(element, [ns_string!("AXMinimized")])?;
    Ok(value.boolean())
}

pub(crate) fn restore_if_minimized(element: &AXUIElement) -> Result<(), AXError> {
    if minimized(element)? == Some(true) {
        perform(element, WindowAction::Minimize(false))?;
    }
    Ok(())
}

pub(crate) fn maximize(element: &AXUIElement, current: Rect, target: Rect) -> Result<(), AXError> {
    let reposition = (current.x, current.y) != (target.x, target.y);
    let resize = (current.width, current.height) != (target.width, target.height);
    // Do not move a fixed-size window if it cannot fill the display.
    if (resize && !settable(element, ns_string!("AXSize"))?)
        || (reposition && !settable(element, ns_string!("AXPosition"))?)
    {
        return Err(AXError::ActionUnsupported);
    }
    if reposition {
        perform(
            element,
            WindowAction::Move {
                x: target.x,
                y: target.y,
            },
        )?;
    }
    if resize {
        perform(
            element,
            WindowAction::Resize {
                width: target.width,
                height: target.height,
            },
        )?;
    }
    Ok(())
}

pub(crate) fn focus(element: &AXUIElement) -> Result<(), AXError> {
    let focused = ns_string!("AXFocused");
    let main = ns_string!("AXMain");
    let key = if settable(element, focused)? {
        Some(focused)
    } else if settable(element, main)? {
        let [subrole] = read(element, [ns_string!("AXSubrole")])?;
        (subrole.get::<CFString>() == Some(ns_string!("AXStandardWindow").as_ref())).then_some(main)
    } else {
        None
    };
    if let Some(key) = key {
        // SAFETY: Both attributes take a CFBoolean. The key and value outlive the call.
        check(unsafe { element.set_attribute_value(key.as_ref(), CFBoolean::new(true).as_ref()) })?;
    }
    perform(element, WindowAction::Raise)
}

pub(crate) fn has_global_focus(
    owner: &AXUIElement,
    element: &AXUIElement,
    owner_active: impl FnOnce() -> bool,
) -> Result<Option<bool>, AXError> {
    // SAFETY: The system-wide AX element requires no arguments.
    let system = unsafe { AXUIElement::new_system_wide() };
    let active = match read(&system, [ns_string!("AXFocusedApplication")]) {
        Ok([app]) => match app.get::<AXUIElement>() {
            Some(app) => app == owner,
            None => return Ok(None),
        },
        // A process started over SSH cannot read the system-wide element.
        Err(_) => owner_active(),
    };
    crate::window::global_focus(active, || {
        let [window] = read(owner, [ns_string!("AXFocusedWindow")])?;
        Ok(window
            .get::<AXUIElement>()
            .map(|focused| focused == element))
    })
}

pub(crate) fn perform(element: &AXUIElement, action: WindowAction) -> Result<(), AXError> {
    use WindowAction::{Close, Minimize, Move, Raise, Resize, ToggleFullscreen, Zoom};

    // SAFETY: AXValue copies the typed input synchronously. All strings, elements
    // and CF values stay alive until the corresponding AX call returns.
    unsafe {
        let (key, value) = match action {
            Move { x, y } if x.is_finite() && y.is_finite() => {
                let mut point = CGPoint::new(x, y);
                (
                    ns_string!("AXPosition"),
                    AXValue::new(AXValueType::CGPoint, NonNull::from(&mut point).cast()),
                )
            }
            Resize { width, height }
                if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 =>
            {
                let mut size = CGSize::new(width, height);
                (
                    ns_string!("AXSize"),
                    AXValue::new(AXValueType::CGSize, NonNull::from(&mut size).cast()),
                )
            }
            Move { .. } | Resize { .. } => return Err(AXError::IllegalArgument),
            Raise => return check(element.perform_action(ns_string!("AXRaise").as_ref())),
            Minimize(minimized) if !minimized || settable(element, ns_string!("AXMinimized"))? => {
                return check(element.set_attribute_value(
                    ns_string!("AXMinimized").as_ref(),
                    CFBoolean::new(minimized).as_ref(),
                ));
            }
            Minimize(_) => return press(element, ns_string!("AXMinimizeButton")),
            Close => return press(element, ns_string!("AXCloseButton")),
            Zoom => return press(element, ns_string!("AXZoomButton")),
            ToggleFullscreen => return press(element, ns_string!("AXFullScreenButton")),
        };
        let value = value.ok_or(AXError::Failure)?;
        check(element.set_attribute_value(key.as_ref(), (*value).as_ref()))
    }
}

fn press(element: &AXUIElement, key: &NSString) -> Result<(), AXError> {
    let [button] = read(element, [key])?;
    let button = button
        .get::<AXUIElement>()
        .ok_or(AXError::ActionUnsupported)?;
    // SAFETY: The value was type-checked, and the action name is a constant string.
    check(unsafe { button.perform_action(ns_string!("AXPress").as_ref()) })
}
