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
    // explorer.exe takes the path as a plain argv entry and applies the file
    // association itself; routing through `cmd /C start` would let cmd
    // reinterpret shell metacharacters inside filenames. For script/HTML
    // extensions whose default Windows handler executes their contents (e.g.
    // WSH on .js), launch notepad.exe explicitly instead of Explorer.
    #[cfg(target_os = "windows")]
    let mut command = {
        let is_executable_text = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "js" | "mjs"
                        | "cjs"
                        | "jsx"
                        | "ts"
                        | "tsx"
                        | "html"
                        | "htm"
                        | "hta"
                        | "sh"
                        | "bat"
                        | "cmd"
                        | "ps1"
                        | "vbs"
                        | "vbe"
                        | "wsf"
                        | "wsh"
                        | "py"
                        | "rb"
                        | "pl"
                )
            });
        let mut command = if is_executable_text {
            Command::new("notepad.exe")
        } else {
            Command::new("explorer")
        };
        command.arg(path);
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

/// Reveals a local file or directory in the OS file manager (Finder / Explorer).
pub fn reveal_path(path: &std::path::Path) -> std::io::Result<()> {
    use std::process::{Command, Stdio};

    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("open");
        command.arg("-R").arg(path);
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = Command::new("explorer");
        command.arg(format!("/select,{}", path.display()));
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(path.parent().unwrap_or(path));
        command
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

/// A code editor found on this machine, for "Open in …".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeEditor {
    pub name: &'static str,
    /// macOS application name (opened with `open -a`).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    app: &'static str,
    /// Command-line launcher used elsewhere.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    cli: &'static str,
}

const CODE_EDITORS: [CodeEditor; 4] = [
    CodeEditor {
        name: "Zed",
        app: "Zed",
        cli: "zed",
    },
    CodeEditor {
        name: "Cursor",
        app: "Cursor",
        cli: "cursor",
    },
    CodeEditor {
        name: "VS Code",
        app: "Visual Studio Code",
        cli: "code",
    },
    CodeEditor {
        name: "Xcode",
        app: "Xcode",
        cli: "xed",
    },
];

/// The first installed editor among Zed, Cursor, VS Code and Xcode.
pub fn code_editor() -> Option<CodeEditor> {
    static FOUND: std::sync::OnceLock<Option<CodeEditor>> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| {
        CODE_EDITORS.into_iter().find(|editor| {
            #[cfg(target_os = "macos")]
            {
                let bundle = format!("{}.app", editor.app);
                let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
                std::path::Path::new("/Applications").join(&bundle).exists()
                    || home.is_some_and(|home| home.join("Applications").join(&bundle).exists())
            }
            #[cfg(not(target_os = "macos"))]
            {
                std::env::var_os("PATH").is_some_and(|paths| {
                    std::env::split_paths(&paths).any(|dir| {
                        dir.join(editor.cli).is_file()
                            || dir.join(format!("{}.cmd", editor.cli)).is_file()
                            || dir.join(format!("{}.exe", editor.cli)).is_file()
                    })
                })
            }
        })
    })
}

/// Opens `path` in `editor`.
pub fn open_in_editor(editor: CodeEditor, path: &std::path::Path) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("open");
        command.arg("-a").arg(editor.app).arg(path);
        command
    };
    #[cfg(not(target_os = "macos"))]
    let mut command = {
        let mut command = Command::new(editor.cli);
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

/// What the OS calls revealing a file in its file manager.
pub fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else if cfg!(target_os = "windows") {
        "Show in Explorer"
    } else {
        "Open Containing Folder"
    }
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
        use objc2::runtime::Bool;
        use objc2::MainThreadMarker;
        use objc2_foundation::{NSBundle, NSError, NSString};
        use objc2_user_notifications::{
            UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest,
            UNUserNotificationCenter,
        };

        if NSBundle::mainBundle().bundleIdentifier().is_none() {
            return;
        }
        let Some(_mtm) = MainThreadMarker::new() else {
            return;
        };
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let deliver_center = center.clone();
        let identifier = identifier.to_string();
        let title = title.to_string();
        let body = body.to_string();
        // Every call re-requests authorization (already-granted requests
        // complete immediately). Posting must happen from the completion
        // handler, otherwise the first notification races the permission
        // prompt and is dropped.
        let completion: block2::RcBlock<dyn Fn(Bool, *mut NSError)> =
            block2::RcBlock::new(move |granted: Bool, _error: *mut NSError| {
                if !granted.as_bool() {
                    return;
                }
                let content = UNMutableNotificationContent::new();
                content.setTitle(&NSString::from_str(&title));
                content.setBody(&NSString::from_str(&body));
                let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
                    &NSString::from_str(&identifier),
                    &content,
                    None,
                );
                deliver_center.addNotificationRequest_withCompletionHandler(&request, None);
            });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &completion,
        );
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
