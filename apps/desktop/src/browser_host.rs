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
    /// Load progress of the current page, 0.0 to 1.0.
    fn progress(&self) -> f32 {
        0.0
    }
    /// Why the current page failed to load (DNS, TLS, refused connection…),
    /// cleared when the next load starts.
    fn load_error(&self) -> Option<String> {
        None
    }
    /// Pages the site asked to open in a new window (`target=_blank`,
    /// `window.open`), oldest first; the app opens them as tabs.
    fn take_new_tab_urls(&mut self) -> Vec<String> {
        Vec::new()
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
    use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::NSView;
    use objc2_foundation::{NSError, NSPoint, NSRect, NSSize, NSString, NSURLRequest, NSURL};
    use objc2_web_kit::{
        WKNavigation, WKNavigationAction, WKNavigationDelegate, WKUIDelegate, WKWebView,
        WKWebViewConfiguration, WKWindowFeatures,
    };
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// `NSURLErrorCancelled`: a load replaced by a newer one, not a failure.
    const URL_ERROR_CANCELLED: isize = -999;
    /// `WebKitErrorFrameLoadInterruptedByPolicyChange`: downloads and the like.
    const FRAME_LOAD_INTERRUPTED: isize = 102;

    /// What the delegate saw since the sync loop last looked.
    #[derive(Default)]
    struct PageEvents {
        load_error: Option<String>,
        new_tabs: Vec<String>,
    }

    struct DelegateIvars {
        events: Rc<RefCell<PageEvents>>,
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements and the class has no Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = DelegateIvars]
        struct PageDelegate;

        unsafe impl NSObjectProtocol for PageDelegate {}

        unsafe impl WKNavigationDelegate for PageDelegate {
            #[unsafe(method(webView:didStartProvisionalNavigation:))]
            fn did_start(&self, _web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
                self.ivars().events.borrow_mut().load_error = None;
            }

            #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
            fn did_fail_provisional(
                &self,
                _web_view: &WKWebView,
                _navigation: Option<&WKNavigation>,
                error: &NSError,
            ) {
                self.record_failure(error);
            }

            #[unsafe(method(webView:didFailNavigation:withError:))]
            fn did_fail(
                &self,
                _web_view: &WKWebView,
                _navigation: Option<&WKNavigation>,
                error: &NSError,
            ) {
                self.record_failure(error);
            }
        }

        unsafe impl WKUIDelegate for PageDelegate {
            #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
            fn create_web_view(
                &self,
                _web_view: &WKWebView,
                _configuration: &WKWebViewConfiguration,
                action: &WKNavigationAction,
                _features: &WKWindowFeatures,
            ) -> Option<Retained<WKWebView>> {
                let request = unsafe { action.request() };
                let url = request
                    .URL()
                    .and_then(|url| url.absoluteString())
                    .map(|url| url.to_string())
                    .filter(|url| !url.is_empty() && url != "about:blank");
                if let Some(url) = url {
                    self.ivars().events.borrow_mut().new_tabs.push(url);
                }
                // No second web view: the app opens the URL as one of its tabs.
                None
            }
        }
    );

    impl PageDelegate {
        fn new(mtm: MainThreadMarker, events: Rc<RefCell<PageEvents>>) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(DelegateIvars { events });
            unsafe { msg_send![super(this), init] }
        }

        fn record_failure(&self, error: &NSError) {
            let code = error.code();
            if code == URL_ERROR_CANCELLED || code == FRAME_LOAD_INTERRUPTED {
                return;
            }
            let message = error.localizedDescription().to_string();
            self.ivars().events.borrow_mut().load_error = Some(message);
        }
    }

    /// `WKWebView` hosted as a subview of the GPUI window's `NSView`.
    #[derive(Default)]
    pub struct MacBrowserHost {
        webview: Option<Retained<WKWebView>>,
        /// The web view holds its delegates weakly; this keeps ours alive.
        delegate: Option<Retained<PageDelegate>>,
        events: Rc<RefCell<PageEvents>>,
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
            let delegate = PageDelegate::new(mtm, Rc::clone(&self.events));
            unsafe {
                webview.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                webview.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            }
            parent.addSubview(&webview);
            self.webview = Some(webview);
            self.delegate = Some(delegate);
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
            self.events.borrow_mut().load_error = None;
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

        fn progress(&self) -> f32 {
            self.webview
                .as_ref()
                .map_or(0.0, |webview| unsafe { webview.estimatedProgress() } as f32)
        }

        fn load_error(&self) -> Option<String> {
            self.events.borrow().load_error.clone()
        }

        fn take_new_tab_urls(&mut self) -> Vec<String> {
            std::mem::take(&mut self.events.borrow_mut().new_tabs)
        }
    }
}
