//! Platform window interactions that GPUI does not expose uniformly.

use gpui::{
    div, App, Div, InteractiveElement, MouseButton, MouseDownEvent, Styled, Window,
    WindowControlArea,
};

/// Empty header strip that moves the window like a native titlebar.
pub fn titlebar_drag_region(debug_name: &'static str) -> Div {
    div()
        .h_full()
        .debug_selector(move || debug_name.to_string())
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, on_titlebar_mouse_down)
}

/// Only macOS needs the app to drive this. Elsewhere the region reports a
/// caption hit-test, so the click must stay unhandled for the OS to run its
/// own move and maximize loops.
pub fn on_titlebar_mouse_down(event: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    #[cfg(target_os = "macos")]
    {
        if event.click_count == 2 {
            window.titlebar_double_click();
        } else {
            begin_window_drag();
        }
        cx.stop_propagation();
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = (event, window, cx);
    }
}

#[cfg(target_os = "macos")]
const APP_ICON_PNG: &[u8] = include_bytes!("../assets/branding/AppIcon.png");

/// Opens a local file with the OS default handler (preview/editor app).
pub fn open_path(path: &std::path::Path) -> std::io::Result<()> {
    use std::process::{Command, Stdio};

    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("open");
        command.arg(path);
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = Command::new("cmd");
        command.args(["/C", "start", ""]).arg(path);
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(path);
        command
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

/// Install the embedded HEX Desktop icon onto `NSApplication` so `cargo run`
/// shows the proper brand icon in the macOS Dock and Cmd+Tab switcher even
/// without an `.app` bundle wrapper.
pub fn set_app_icon() {
    #[cfg(target_os = "macos")]
    {
        use objc2::{AnyThread, MainThreadMarker};
        use objc2_app_kit::{NSApplication, NSImage};
        use objc2_foundation::NSData;

        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let data = NSData::with_bytes(APP_ICON_PNG);
        if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
            let app = NSApplication::sharedApplication(mtm);
            unsafe { app.setApplicationIconImage(Some(&image)) };
        }
    }
}

/// Updates the macOS Dock tile badge; `None` clears it. No-op off macOS.
pub fn set_dock_badge(label: Option<&str>) {
    #[cfg(target_os = "macos")]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::NSApplication;
        use objc2_foundation::NSString;

        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let label = label.map(NSString::from_str);
        NSApplication::sharedApplication(mtm)
            .dockTile()
            .setBadgeLabel(label.as_deref());
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = label;
    }
}

/// Bounces the Dock icon to request attention. No-op off macOS.
pub fn request_attention() {
    #[cfg(target_os = "macos")]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSApplication, NSRequestUserAttentionType};

        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        NSApplication::sharedApplication(mtm)
            .requestUserAttention(NSRequestUserAttentionType::InformationalRequest);
    }
}

/// Posts a local user notification on macOS. Unbundled `cargo run` binaries
/// have no bundle identifier and `UNUserNotificationCenter` cannot post for
/// them, so the call is a silent no-op there; the Dock badge still applies.
pub fn post_notification(identifier: &str, title: &str, body: &str) {
    #[cfg(target_os = "macos")]
    {
        use std::sync::Once;
        use objc2::MainThreadMarker;
        use objc2_foundation::{NSBundle, NSError, NSString};
        use objc2_user_notifications::{
            UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest,
            UNUserNotificationCenter,
        };

        static AUTHORIZATION: Once = Once::new();

        if NSBundle::mainBundle().bundleIdentifier().is_none() {
            return;
        }
        let Some(_mtm) = MainThreadMarker::new() else {
            return;
        };
        let center = UNUserNotificationCenter::currentNotificationCenter();
        AUTHORIZATION.call_once(|| {
            let completion: block2::RcBlock<dyn Fn(objc2::runtime::Bool, *mut NSError)> =
                block2::RcBlock::new(|_granted, _error| {});
            center.requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
                &completion,
            );
        });
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(title));
        content.setBody(&NSString::from_str(body));
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(identifier),
            &content,
            None,
        );
        center.addNotificationRequest_withCompletionHandler(&request, None);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (identifier, title, body);
    }
}

#[cfg(target_os = "macos")]
fn begin_window_drag() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(event) = NSApplication::sharedApplication(mtm).currentEvent() else {
        return;
    };
    let Some(ns_window) = event.window(mtm) else {
        return;
    };
    ns_window.performWindowDragWithEvent(&event);
}
