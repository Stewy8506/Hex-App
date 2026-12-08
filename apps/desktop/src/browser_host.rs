//! Platform webview host for the workbench browser surface.
//!
//! The browser model (tabs, history, address parsing) is shared and lives in
//! [`crate::workbench`]; this module only owns the native web view. macOS hosts
//! a `WKWebView` as a subview of the GPUI window. Other platforms fall back to
//! the external browser until their native host lands.

use gpui::{Bounds, Pixels, Window};

/// Native web view embedded in the workbench panel.
pub trait BrowserHost {
    /// Whether this platform has an embedded web view.
    fn available(&self) -> bool;
    /// Creates the native view if needed.
    fn show(&mut self, window: &mut Window) -> Result<(), String>;
    /// Hides or shows the native view without destroying it.
    fn set_visible(&mut self, visible: bool);
    /// Positions the native view over the panel content rect.
    fn set_bounds(&mut self, bounds: Bounds<Pixels>);
    fn navigate(&mut self, url: &str) -> Result<(), String>;
    fn go_back(&mut self);
    fn go_forward(&mut self);
    fn reload(&mut self);
    /// Removes the native view from the window.
    fn close(&mut self);
    /// Whether the current page is still loading.
    fn is_loading(&self) -> bool {
        false
    }
    /// The loaded page's `<title>`, if any.
    fn page_title(&self) -> Option<String> {
        None
    }
    /// Where the view ended up after redirects and in-page navigation.
    fn current_url(&self) -> Option<String> {
        None
    }
}

/// Creates the host for the current platform.
pub fn new_host() -> Box<dyn BrowserHost> {
    #[cfg(target_os = "macos")]
    {
        Box::new(macos::MacBrowserHost::default())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Box::new(FallbackBrowserHost)
    }
}

/// Used where no embedded web view is implemented yet; the surface still
/// offers the address bar and "open externally".
#[derive(Default)]
pub struct FallbackBrowserHost;

impl BrowserHost for FallbackBrowserHost {
    fn available(&self) -> bool {
        false
    }

    fn show(&mut self, _window: &mut Window) -> Result<(), String> {
        Err("The embedded browser is not available on this platform yet.".to_string())
    }

    fn set_visible(&mut self, _visible: bool) {}

    fn set_bounds(&mut self, _bounds: Bounds<Pixels>) {}

    fn navigate(&mut self, _url: &str) -> Result<(), String> {
        Err("The embedded browser is not available on this platform yet.".to_string())
    }

    fn go_back(&mut self) {}

    fn go_forward(&mut self) {}

    fn reload(&mut self) {}

    fn close(&mut self) {}
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::NSView;
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, NSURLRequest, NSURL};
    use objc2_web_kit::{WKWebView, WKWebViewConfiguration};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// `WKWebView` hosted as a subview of the GPUI window's `NSView`.
    #[derive(Default)]
    pub struct MacBrowserHost {
        webview: Option<Retained<WKWebView>>,
    }

    fn parent_view(window: &Window) -> Result<&'static NSView, String> {
        let handle = HasWindowHandle::window_handle(window)
            .map_err(|error| format!("No native window handle: {error}"))?;
        match handle.as_raw() {
            RawWindowHandle::AppKit(appkit) => {
                // SAFETY: AppKit hands us a live NSView for the lifetime of the window.
                Ok(unsafe { &*(appkit.ns_view.as_ptr() as *const NSView) })
            }
            _ => Err("The embedded browser requires an AppKit window.".to_string()),
        }
    }

    impl BrowserHost for MacBrowserHost {
        fn available(&self) -> bool {
            true
        }

        fn show(&mut self, window: &mut Window) -> Result<(), String> {
            if self.webview.is_some() {
                return Ok(());
            }
            let mtm = MainThreadMarker::new().ok_or_else(|| {
                "The embedded browser must be created on the main thread.".to_string()
            })?;
            let parent = parent_view(window)?;
            let configuration = unsafe { WKWebViewConfiguration::new(mtm) };
            let frame = parent.bounds();
            let webview = unsafe {
                WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &configuration)
            };
            parent.addSubview(&webview);
            self.webview = Some(webview);
            Ok(())
        }

        fn set_visible(&mut self, visible: bool) {
            if let Some(webview) = &self.webview {
                webview.setHidden(!visible);
            }
        }

        fn set_bounds(&mut self, bounds: Bounds<Pixels>) {
            let Some(webview) = &self.webview else {
                return;
            };
            let Some(parent) = (unsafe { webview.superview() }) else {
                return;
            };
            let parent_bounds = parent.bounds();
            let flipped = parent.isFlipped();
            let x = f32::from(bounds.origin.x);
            let y = if flipped {
                f32::from(bounds.origin.y)
            } else {
                parent_bounds.size.height as f32 - f32::from(bounds.origin.y + bounds.size.height)
            };
            let frame = NSRect::new(
                NSPoint::new(x as f64, y as f64),
                NSSize::new(
                    f32::from(bounds.size.width) as f64,
                    f32::from(bounds.size.height) as f64,
                ),
            );
            webview.setFrame(frame);
            webview.setHidden(false);
        }

        fn navigate(&mut self, url: &str) -> Result<(), String> {
            let Some(webview) = &self.webview else {
                return Err("The embedded browser is not ready.".to_string());
            };
            let text = NSString::from_str(url);
            let parsed = NSURL::URLWithString(&text)
                .ok_or_else(|| format!("Invalid browser address: {url}"))?;
            let request = NSURLRequest::requestWithURL(&parsed);
            unsafe { webview.loadRequest(&request) };
            Ok(())
        }

        fn go_back(&mut self) {
            if let Some(webview) = &self.webview {
                unsafe { webview.goBack() };
            }
        }

        fn go_forward(&mut self) {
            if let Some(webview) = &self.webview {
                unsafe { webview.goForward() };
            }
        }

        fn reload(&mut self) {
            if let Some(webview) = &self.webview {
                unsafe { webview.reload() };
            }
        }

        fn close(&mut self) {
            if let Some(webview) = self.webview.take() {
                webview.removeFromSuperview();
            }
        }

        fn is_loading(&self) -> bool {
            self.webview
                .as_ref()
                .is_some_and(|webview| unsafe { webview.isLoading() })
        }

        fn page_title(&self) -> Option<String> {
            let webview = self.webview.as_ref()?;
            let title = unsafe { webview.title() }?.to_string();
            (!title.trim().is_empty()).then_some(title)
        }

        fn current_url(&self) -> Option<String> {
            let webview = self.webview.as_ref()?;
            let url = unsafe { webview.URL() }?;
            url.absoluteString().map(|text| text.to_string())
        }
    }
}
