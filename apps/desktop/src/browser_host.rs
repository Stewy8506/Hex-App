//! Platform webview host for the workbench browser surface.
//!
//! The browser model (tabs, history, address parsing) is shared and lives in
//! [`crate::workbench`]; this module only owns the native web views. macOS
//! keeps one `WKWebView` per tab (up to [`MAX_LIVE_PAGES`], least recently
//! used evicted) as subviews of the GPUI window, so switching tabs keeps
//! scroll position, form state and running pages. Other platforms fall back
//! to the external browser until their native host lands.

use gpui::{Bounds, Pixels, Window};

/// Web views kept alive at once; switching back to an evicted tab reloads it.
pub const MAX_LIVE_PAGES: usize = 6;

/// What a find-in-page request reported back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FindUpdate {
    /// Whether the last search step found (and selected) a match.
    pub found: Option<bool>,
    /// How many times the query occurs in the page's text.
    pub total: Option<usize>,
}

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
    /// Points the host at the page for tab `key`, creating it if needed.
    /// Returns whether that page was already live (no reload needed).
    fn activate(&mut self, _key: u64) -> bool {
        false
    }
    /// Drops the page for a closed tab.
    fn discard(&mut self, _key: u64) {}
    /// Selects the next (or previous) match of `query` in the active page;
    /// `recount` also counts every match. An empty query clears the search.
    fn find(&mut self, _query: &str, _backwards: bool, _recount: bool) {}
    /// Results of `find` that arrived since the last call.
    fn take_find_update(&mut self) -> Option<FindUpdate> {
        None
    }
    /// Page zoom of the active page (1.0 = 100%).
    fn set_zoom(&mut self, _zoom: f32) {}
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
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
    use objc2_app_kit::NSView;
    use objc2_foundation::{
        NSError, NSNumber, NSPoint, NSRect, NSSize, NSString, NSURLRequest, NSURL,
    };
    use objc2_web_kit::{
        WKFindConfiguration, WKFindResult, WKNavigation, WKNavigationAction, WKNavigationDelegate,
        WKUIDelegate, WKWebView, WKWebViewConfiguration, WKWindowFeatures,
    };
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::RefCell;
    use std::ptr::NonNull;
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
        find: Option<FindUpdate>,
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

    /// One tab's `WKWebView` and the delegate that reports its events.
    struct Page {
        key: u64,
        webview: Retained<WKWebView>,
        /// The web view holds its delegates weakly; this keeps ours alive.
        _delegate: Retained<PageDelegate>,
        events: Rc<RefCell<PageEvents>>,
        /// Last activation, for evicting the least recently used page.
        used: u64,
    }

    /// `WKWebView`s hosted as subviews of the GPUI window's `NSView`, one per
    /// tab; only the active one is shown.
    #[derive(Default)]
    pub struct MacBrowserHost {
        parent: Option<Retained<NSView>>,
        pages: Vec<Page>,
        active: u64,
        clock: u64,
        frame: Option<NSRect>,
        visible: bool,
        zoom: f64,
        /// A load asked for before the window was known, by tab key.
        pending: Option<(u64, String)>,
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

    impl MacBrowserHost {
        fn page(&self) -> Option<&Page> {
            self.pages.iter().find(|page| page.key == self.active)
        }

        fn webview(&self) -> Option<&WKWebView> {
            self.page().map(|page| &*page.webview)
        }

        /// The active tab's page, created once the window is known.
        fn ensure_page(&mut self) -> Option<&Page> {
            if self.page().is_none() {
                let parent = self.parent.clone()?;
                let mtm = MainThreadMarker::new()?;
                let configuration = unsafe { WKWebViewConfiguration::new(mtm) };
                let frame = self.frame.unwrap_or_else(|| parent.bounds());
                let webview = unsafe {
                    WKWebView::initWithFrame_configuration(
                        WKWebView::alloc(mtm),
                        frame,
                        &configuration,
                    )
                };
                let events = Rc::new(RefCell::new(PageEvents::default()));
                let delegate = PageDelegate::new(mtm, Rc::clone(&events));
                unsafe {
                    webview.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                    webview.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                    if self.zoom > 0.0 {
                        webview.setPageZoom(self.zoom);
                    }
                }
                webview.setHidden(!self.visible);
                parent.addSubview(&webview);
                if let Some((_, url)) = self.pending.take().filter(|(key, _)| *key == self.active) {
                    if let Some(parsed) = NSURL::URLWithString(&NSString::from_str(&url)) {
                        unsafe { webview.loadRequest(&NSURLRequest::requestWithURL(&parsed)) };
                    }
                }
                self.pages.push(Page {
                    key: self.active,
                    webview,
                    _delegate: delegate,
                    events,
                    used: self.clock,
                });
                self.evict();
            }
            self.page()
        }

        /// Keeps at most [`MAX_LIVE_PAGES`], dropping the least recently used.
        fn evict(&mut self) {
            while self.pages.len() > MAX_LIVE_PAGES {
                let Some(index) = self
                    .pages
                    .iter()
                    .enumerate()
                    .filter(|(_, page)| page.key != self.active)
                    .min_by_key(|(_, page)| page.used)
                    .map(|(index, _)| index)
                else {
                    return;
                };
                self.pages.remove(index).webview.removeFromSuperview();
            }
        }
    }

    impl BrowserHost for MacBrowserHost {
        fn available(&self) -> bool {
            true
        }

        fn show(&mut self, window: &mut Window) -> Result<(), String> {
            if self.parent.is_none() {
                MainThreadMarker::new().ok_or_else(|| {
                    "The embedded browser must be created on the main thread.".to_string()
                })?;
                self.parent = Some(parent_view(window)?.retain());
            }
            self.ensure_page();
            Ok(())
        }

        fn set_visible(&mut self, visible: bool) {
            self.visible = visible;
            for page in &self.pages {
                page.webview
                    .setHidden(!(visible && page.key == self.active));
            }
        }

        fn set_bounds(&mut self, bounds: Bounds<Pixels>) {
            let Some(parent) = self.parent.as_ref() else {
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
            self.frame = Some(frame);
            if let Some(webview) = self.webview() {
                webview.setFrame(frame);
            }
        }

        fn navigate(&mut self, url: &str) -> Result<(), String> {
            let text = NSString::from_str(url);
            let parsed = NSURL::URLWithString(&text)
                .ok_or_else(|| format!("Invalid browser address: {url}"))?;
            if self.parent.is_none() {
                // Loads as soon as the browser is first shown.
                self.pending = Some((self.active, url.to_string()));
                return Ok(());
            }
            let Some(page) = self.ensure_page() else {
                return Err("The embedded browser is not ready.".to_string());
            };
            let request = NSURLRequest::requestWithURL(&parsed);
            page.events.borrow_mut().load_error = None;
            unsafe { page.webview.loadRequest(&request) };
            Ok(())
        }

        fn go_back(&mut self) {
            if let Some(webview) = self.webview() {
                unsafe { webview.goBack() };
            }
        }

        fn go_forward(&mut self) {
            if let Some(webview) = self.webview() {
                unsafe { webview.goForward() };
            }
        }

        fn reload(&mut self) {
            if let Some(webview) = self.webview() {
                unsafe { webview.reload() };
            }
        }

        fn close(&mut self) {
            for page in self.pages.drain(..) {
                page.webview.removeFromSuperview();
            }
        }

        fn is_loading(&self) -> bool {
            self.webview()
                .is_some_and(|webview| unsafe { webview.isLoading() })
        }

        fn page_title(&self) -> Option<String> {
            let title = unsafe { self.webview()?.title() }?.to_string();
            (!title.trim().is_empty()).then_some(title)
        }

        fn current_url(&self) -> Option<String> {
            let url = unsafe { self.webview()?.URL() }?;
            url.absoluteString().map(|text| text.to_string())
        }

        fn progress(&self) -> f32 {
            self.webview()
                .map_or(0.0, |webview| unsafe { webview.estimatedProgress() } as f32)
        }

        fn load_error(&self) -> Option<String> {
            self.page()
                .and_then(|page| page.events.borrow().load_error.clone())
        }

        fn take_new_tab_urls(&mut self) -> Vec<String> {
            self.pages
                .iter()
                .flat_map(|page| std::mem::take(&mut page.events.borrow_mut().new_tabs))
                .collect()
        }

        fn activate(&mut self, key: u64) -> bool {
            self.clock += 1;
            self.active = key;
            let clock = self.clock;
            let warm = match self.pages.iter_mut().find(|page| page.key == key) {
                Some(page) => {
                    page.used = clock;
                    true
                }
                None => false,
            };
            self.ensure_page();
            if let (Some(frame), Some(webview)) = (self.frame, self.webview()) {
                webview.setFrame(frame);
            }
            self.set_visible(self.visible);
            warm
        }

        fn discard(&mut self, key: u64) {
            if let Some(index) = self.pages.iter().position(|page| page.key == key) {
                self.pages.remove(index).webview.removeFromSuperview();
            }
        }

        fn find(&mut self, query: &str, backwards: bool, recount: bool) {
            let Some(page) = self.page() else {
                return;
            };
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            if query.is_empty() {
                let clear = NSString::from_str("window.getSelection().removeAllRanges()");
                unsafe {
                    page.webview
                        .evaluateJavaScript_completionHandler(&clear, None)
                };
                page.events.borrow_mut().find = None;
                return;
            }
            let configuration = unsafe { WKFindConfiguration::new(mtm) };
            unsafe {
                configuration.setBackwards(backwards);
                configuration.setCaseSensitive(false);
                configuration.setWraps(true);
            }
            let events = Rc::clone(&page.events);
            let on_found = RcBlock::new(move |result: NonNull<WKFindResult>| {
                let found = unsafe { result.as_ref().matchFound() };
                let mut events = events.borrow_mut();
                events.find.get_or_insert_with(FindUpdate::default).found = Some(found);
            });
            unsafe {
                page.webview.findString_withConfiguration_completionHandler(
                    &NSString::from_str(query),
                    Some(&configuration),
                    &on_found,
                );
            }
            if !recount {
                return;
            }
            // WebKit's find doesn't count; count case-insensitively in the text.
            let quoted = serde_json::to_string(query).unwrap_or_else(|_| "\"\"".to_string());
            let script = format!(
                "(function(q){{q=q.toLowerCase();var t=((document.body&&document.body.innerText)||'').toLowerCase();var n=0,i=0;while(q&&(i=t.indexOf(q,i))!==-1){{n++;i+=q.length;}}return n;}})({quoted})"
            );
            let events = Rc::clone(&page.events);
            let on_count = RcBlock::new(move |value: *mut AnyObject, _error: *mut NSError| {
                // SAFETY: WebKit passes a live object (or null) for the call.
                let Some(value) = (unsafe { value.as_ref() }) else {
                    return;
                };
                if let Some(number) = value.downcast_ref::<NSNumber>() {
                    let total = number.integerValue().max(0) as usize;
                    let mut events = events.borrow_mut();
                    events.find.get_or_insert_with(FindUpdate::default).total = Some(total);
                }
            });
            unsafe {
                page.webview.evaluateJavaScript_completionHandler(
                    &NSString::from_str(&script),
                    Some(&on_count),
                );
            }
        }

        fn take_find_update(&mut self) -> Option<FindUpdate> {
            self.page()
                .and_then(|page| page.events.borrow_mut().find.take())
        }

        fn set_zoom(&mut self, zoom: f32) {
            self.zoom = f64::from(zoom);
            if let Some(webview) = self.webview() {
                unsafe { webview.setPageZoom(self.zoom) };
            }
        }
    }
}
