use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFNumber, CFString, CFType, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGError, CGEvent, CGGetDisplaysWithRect, CGRectMakeWithDictionaryRepresentation,
    CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID, kCGWindowAlpha,
    kCGWindowBackingLocationVideoMemory, kCGWindowBounds, kCGWindowIsOnscreen, kCGWindowLayer,
    kCGWindowMemoryUsage, kCGWindowName, kCGWindowNumber, kCGWindowOwnerPID, kCGWindowSharingState,
    kCGWindowStoreType,
};

use crate::{QuartzWindow, Rect};

/// Current cursor in the same global points as the window frames.
pub fn cursor_position() -> Option<(f64, f64)> {
    let event = CGEvent::new(None)?;
    let point = CGEvent::location(Some(&event));
    Some((point.x, point.y))
}

impl Rect {
    /// A display intersecting this frame, if any.
    pub fn display(&self) -> Option<u32> {
        let rect = CGRect::new(
            CGPoint::new(self.x, self.y),
            CGSize::new(self.width, self.height),
        );
        let mut display = 0;
        let mut count = 0;
        // SAFETY: The output holds exactly one display ID.
        let status = unsafe { CGGetDisplaysWithRect(rect, 1, &raw mut display, &raw mut count) };
        (status == CGError::Success && count == 1).then_some(display)
    }
}

/// For on-screen queries, the list runs from front to back. None means no GUI session.
pub fn quartz_windows(on_screen_only: bool) -> Option<Vec<QuartzWindow>> {
    let options = if on_screen_only {
        CGWindowListOption::OptionOnScreenOnly
    } else {
        CGWindowListOption::OptionAll
    };
    let list = CGWindowListCopyWindowInfo(options, kCGNullWindowID)?;
    // SAFETY: CGWindowListCopyWindowInfo returns an array of CF dictionaries.
    let dictionaries = unsafe { list.cast_unchecked::<CFDictionary>() };
    Some(dictionaries.iter().filter_map(|dict| read(&dict)).collect())
}

fn read(dict: &CFDictionary) -> Option<QuartzWindow> {
    // SAFETY: Window dictionaries have CFString keys and CF objects for values.
    let values = unsafe { dict.cast_unchecked::<CFString, CFType>() };
    let number = |key: &CFString| values.get(key)?.downcast::<CFNumber>().ok();
    let boolean = |key: &CFString| {
        values
            .get(key)
            .and_then(|v| v.downcast::<CFBoolean>().ok())
            .is_some_and(|v| v.as_bool())
    };
    let mut rect = CGRect::ZERO;
    // SAFETY: The SDK exports immutable string keys. The bounds dictionary and
    // writable CGRect stay alive through the conversion.
    unsafe {
        let bounds = values
            .get(kCGWindowBounds)?
            .downcast::<CFDictionary>()
            .ok()?;
        if !CGRectMakeWithDictionaryRepresentation(Some(&bounds), &raw mut rect) {
            return None;
        }
        Some(QuartzWindow {
            id: number(kCGWindowNumber)?.as_i32()?.cast_unsigned(),
            pid: number(kCGWindowOwnerPID)?.as_i32()?,
            title: values
                .get(kCGWindowName)
                .and_then(|v| v.downcast::<CFString>().ok())
                .map(|s| s.to_string()),
            frame: Rect {
                x: rect.origin.x,
                y: rect.origin.y,
                width: rect.size.width,
                height: rect.size.height,
            },
            layer: number(kCGWindowLayer)?.as_i32()?,
            on_screen: boolean(kCGWindowIsOnscreen),
            alpha: number(kCGWindowAlpha).and_then(|v| v.as_f64()),
            memory_bytes: number(kCGWindowMemoryUsage).and_then(|v| v.as_i64()),
            store_type: number(kCGWindowStoreType).and_then(|v| v.as_i32()),
            sharing_state: number(kCGWindowSharingState).and_then(|v| v.as_i32()),
            in_video_memory: boolean(kCGWindowBackingLocationVideoMemory),
        })
    }
}
