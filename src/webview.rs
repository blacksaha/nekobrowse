//! Thin, safe-ish wrappers over the WebView2 COM API.
//!
//! One `WebViewHost` is one WebView2 controller living inside our Win32
//! window. The browser UI, each tab and internal pages are all separate
//! hosts, exactly like the original app's WebView2-based architecture.

use std::path::Path;
use std::sync::mpsc;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CapturePreviewCompletedHandler, ClearBrowsingDataCompletedHandler,
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    PrintToPdfCompletedHandler, take_pwstr,
    wait_with_pump, TrySuspendCompletedHandler,
};
use windows::core::{BOOL, Error, HSTRING, ComObjectInner, Interface, PCWSTR, Result};
use windows::Win32::Foundation::{E_FAIL, HWND, RECT, S_OK};
use windows::Win32::System::Com::{STGM_CREATE, STGM_SHARE_DENY_WRITE, STGM_WRITE};
use windows::Win32::UI::Shell::SHCreateStreamOnFileEx;

/// Create the shared WebView2 environment for a user-data folder.
pub fn create_environment(user_data_dir: &Path, extra_args: &str) -> Result<ICoreWebView2Environment> {
    let options = CoreWebView2EnvironmentOptions::default();
    unsafe {
        options.set_additional_browser_arguments(extra_args.to_string());
    }
    let options = options
        .into_object()
        .into_interface::<ICoreWebView2EnvironmentOptions>();
    let data = HSTRING::from(user_data_dir.to_string_lossy().to_string());
    let (tx, rx) = mpsc::channel();
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |result, env| {
            let _ = tx.send((result, env));
            Ok(())
        },
    ));
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &data,
            &options,
            &handler,
        )?;
    }
    let (result, env) = wait_with_pump(rx).map_err(|e| Error::new(E_FAIL, format!("{e:?}")))?;
    result?;
    env.ok_or_else(|| Error::new(E_FAIL, "WebView2 environment creation returned no environment"))
}

/// A live WebView2 controller + its core webview interface.
#[derive(Clone)]
pub struct WebViewHost {
    pub controller: ICoreWebView2Controller,
    pub core: ICoreWebView2,
}

impl WebViewHost {
    /// Create a webview as a child of `hwnd`.
    pub fn create(
        env: &ICoreWebView2Environment,
        hwnd: HWND,
        bounds: RECT,
        private: bool,
    ) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |result, controller| {
                let _ = tx.send((result, controller));
                Ok(())
            },
        ));
        if private {
            let env10: ICoreWebView2Environment10 = env.cast()?;
            let options = unsafe { env10.CreateCoreWebView2ControllerOptions()? };
            unsafe {
                options.SetProfileName(&HSTRING::from("InPrivate"))?;
                options.SetIsInPrivateModeEnabled(true)?;
                env10.CreateCoreWebView2ControllerWithOptions(hwnd, &options, &handler)?;
            }
        } else {
            unsafe { env.CreateCoreWebView2Controller(hwnd, &handler)? };
        }
        let (result, controller) =
            wait_with_pump(rx).map_err(|e| Error::new(E_FAIL, format!("{e:?}")))?;
        result?;
        let controller = controller
            .ok_or_else(|| Error::new(E_FAIL, "WebView2 controller creation returned nothing"))?;
        let core = unsafe { controller.CoreWebView2()? };
        unsafe {
            controller.SetBounds(bounds)?;
            controller.SetIsVisible(true)?;
        }
        if let Ok(c2) = controller.cast::<ICoreWebView2Controller2>() {
            let white = COREWEBVIEW2_COLOR {
                A: 255,
                R: 255,
                G: 255,
                B: 255,
            };
            let _ = unsafe { c2.SetDefaultBackgroundColor(white) };
        }
        Ok(Self { controller, core })
    }

    pub fn set_bounds(&self, r: RECT) -> Result<()> {
        unsafe { self.controller.SetBounds(r) }
    }

    pub fn set_visible(&self, visible: bool) -> Result<()> {
        unsafe { self.controller.SetIsVisible(visible) }
    }

    /// Bring this controller's window to the top of the sibling z-order.
    pub fn raise(&self) -> Result<()> {
        unsafe {
            let mut hwnd = windows::Win32::Foundation::HWND::default();
            self.controller.ParentWindow(&mut hwnd)?;
            windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
                hwnd,
                Some(windows::Win32::UI::WindowsAndMessaging::HWND_TOP),
                0,
                0,
                0,
                0,
                windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                    | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                    | windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE,
            )?;
        }
        Ok(())
    }

    pub fn focus(&self) {
        unsafe {
            let _ = self
                .controller
                .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    }

    pub fn navigate(&self, url: &str) -> Result<()> {
        let h = HSTRING::from(url);
        unsafe { self.core.Navigate(&h) }
    }

    pub fn navigate_html(&self, html: &str) -> Result<()> {
        let h = HSTRING::from(html);
        unsafe { self.core.NavigateToString(&h) }
    }

    pub fn back(&self) -> Result<()> {
        unsafe { self.core.GoBack() }
    }

    pub fn forward(&self) -> Result<()> {
        unsafe { self.core.GoForward() }
    }

    pub fn reload(&self) -> Result<()> {
        unsafe { self.core.Reload() }
    }

    pub fn stop(&self) -> Result<()> {
        unsafe { self.core.Stop() }
    }

    pub fn can_go_back(&self) -> bool {
        unsafe {
            let mut b = windows::core::BOOL(0);
            self.core.CanGoBack(&mut b).is_ok() && b.as_bool()
        }
    }

    pub fn can_go_forward(&self) -> bool {
        unsafe {
            let mut b = windows::core::BOOL(0);
            self.core.CanGoForward(&mut b).is_ok() && b.as_bool()
        }
    }

    pub fn url(&self) -> String {
        unsafe {
            let mut p = windows::core::PWSTR::null();
            if self.core.Source(&mut p).is_ok() {
                take_pwstr(p)
            } else {
                String::new()
            }
        }
    }

    pub fn title(&self) -> String {
        unsafe {
            let mut p = windows::core::PWSTR::null();
            if self.core.DocumentTitle(&mut p).is_ok() {
                take_pwstr(p)
            } else {
                String::new()
            }
        }
    }

    pub fn post_json(&self, json: &str) -> Result<()> {
        let h = HSTRING::from(json);
        unsafe { self.core.PostWebMessageAsJson(&h) }
    }

    pub fn execute(&self, js: &str) -> Result<()> {
        let h = HSTRING::from(js);
        unsafe { self.core.ExecuteScript(&h, None)? };
        Ok(())
    }

    pub fn devtools_call(&self, method: &str, params: &str) -> Result<()> {
        let m = HSTRING::from(method);
        let p = HSTRING::from(params);
        unsafe { self.core.CallDevToolsProtocolMethod(&m, &p, None)? };
        Ok(())
    }

    pub fn zoom(&self) -> f64 {
        unsafe {
            let mut z = 0f64;
            if self.controller.ZoomFactor(&mut z).is_ok() && z > 0.0 {
                z
            } else {
                1.0
            }
        }
    }

    pub fn set_zoom(&self, factor: f64) {
        let f = factor.clamp(0.25, 5.0);
        unsafe {
            let _ = self.controller.SetZoomFactor(f);
        }
    }

    /// Configure webview settings; `is_ui` relaxes a few browser defaults for
    /// our own chrome pages.
    pub fn init_settings(&self, is_ui: bool) -> Result<()> {
        unsafe {
            let s = self.core.Settings()?;
            s.SetAreDevToolsEnabled(cfg!(debug_assertions))?;
            s.SetIsStatusBarEnabled(false)?;
            s.SetAreDefaultScriptDialogsEnabled(true)?;
            if let Ok(s3) = s.cast::<ICoreWebView2Settings3>() {
                s3.SetAreBrowserAcceleratorKeysEnabled(false)?;
            }
            if is_ui {
                s.SetAreDefaultContextMenusEnabled(false)?;
            } else if let Ok(s5) = s.cast::<ICoreWebView2Settings5>() {
                let _ = s5.SetIsPinchZoomEnabled(true);
            }
        }
        Ok(())
    }

    /// Map a virtual host name (e.g. `app.local`) to a folder on disk.
    pub fn map_host(&self, host: &str, dir: &Path) -> Result<()> {
        let v: ICoreWebView2_3 = self.core.cast()?;
        let h = HSTRING::from(host);
        let d = HSTRING::from(dir.to_string_lossy().to_string());
        unsafe {
            v.SetVirtualHostNameToFolderMapping(
                &h,
                &d,
                COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS,
            )
        }
    }

    /// Suntikkan skrip yang berjalan di awal setiap dokumen (semua frame).
    pub fn add_document_script(&self, js: &str) -> Result<()> {
        let handler = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
            |_hr, _id: String| Ok(()),
        ));
        unsafe {
            self.core
                .AddScriptToExecuteOnDocumentCreated(&HSTRING::from(js), &handler)?;
        }
        Ok(())
    }

    /// Set how eagerly WebView2 releases caches. `low` shrinks memory for
    /// background work; `false` restores normal behavior for active pages.
    pub fn set_memory_level(&self, low: bool) {
        let Ok(v) = self.core.cast::<ICoreWebView2_19>() else {
            return;
        };
        let level = if low {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
        } else {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
        };
        unsafe {
            let _ = v.SetMemoryUsageTargetLevel(level);
        }
    }

    /// Put the page to sleep so WebView2 can release the renderer's memory.
    /// The webview must be hidden first or this fails with ERROR_INVALID_STATE.
    pub fn suspend(&self) -> Result<()> {
        let v: ICoreWebView2_3 = self.core.cast()?;
        self.set_memory_level(true);
        let handler = TrySuspendCompletedHandler::create(Box::new(|_hr, _ok| Ok(())));
        unsafe { v.TrySuspend(&handler) }
    }

    /// Wake a suspended webview. Showing it again also resumes it automatically.
    pub fn resume(&self) -> Result<()> {
        let v: ICoreWebView2_3 = self.core.cast()?;
        let r = unsafe { v.Resume() };
        self.set_memory_level(false);
        r
    }

    pub fn is_suspended(&self) -> bool {
        let Ok(v) = self.core.cast::<ICoreWebView2_3>() else {
            return false;
        };
        let mut b = BOOL(0);
        unsafe { v.IsSuspended(&mut b) }.is_ok() && b.as_bool()
    }
    /// Simpan halaman sebagai PDF di `path`; `done` dipanggil dengan status berhasil.
    pub fn print_pdf(&self, path: &str, done: Box<dyn Fn(bool) + Send>) -> Result<()> {
        let v: ICoreWebView2_7 = self.core.cast()?;
        let handler = PrintToPdfCompletedHandler::create(Box::new(move |_hr, ok| {
            done(ok);
            Ok(())
        }));
        unsafe { v.PrintToPdf(&HSTRING::from(path), None, &handler) }
    }

    /// Tangkap halaman yang terlihat sebagai PNG di `path`.
    pub fn capture_png(&self, path: &str, done: Box<dyn Fn(bool) + Send>) -> Result<()> {
        let stream = unsafe {
            SHCreateStreamOnFileEx(
                &HSTRING::from(path),
                (STGM_CREATE | STGM_WRITE | STGM_SHARE_DENY_WRITE).0,
                0,
                true,
                None,
            )?
        };
        let handler = CapturePreviewCompletedHandler::create(Box::new(move |hr| {
            done(hr.is_ok());
            Ok(())
        }));
        unsafe {
            self.core
                .CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &stream, &handler)
        }
    }


    pub fn close(&self) {
        unsafe {
            let _ = self.controller.Close();
        }
    }

    /// The browsing profile shared by every non-private view in this session.
    pub fn profile(&self) -> Result<ICoreWebView2Profile> {
        let v13: ICoreWebView2_13 = self.core.cast()?;
        unsafe { v13.Profile() }
    }

    /// Clear browsing data for this profile. Completion is delivered through
    /// `on_done` on the UI thread, so callers must not block on it.
    pub fn clear_browsing_data(
        &self,
        kinds: COREWEBVIEW2_BROWSING_DATA_KINDS,
        on_done: impl FnMut(Result<()>) + 'static,
    ) -> Result<()> {
        let mut on_done = on_done;
        let handler = ClearBrowsingDataCompletedHandler::create(Box::new(move |res| {
            on_done(res);
            Ok(())
        }));
        let profile: ICoreWebView2Profile2 = self.profile()?.cast()?;
        unsafe { profile.ClearBrowsingData(kinds, &handler) }
    }

    /// Edge tracking prevention level for this profile. STRICT blocks
    /// third-party cookies and resources from tracking domains; BALANCED is
    /// the WebView2 default. This is the closest WebView2 gets to a cookie
    /// policy setting - there is no content-setting API for cookies.
    pub fn set_tracking_prevention(&self, strict: bool) -> Result<()> {
        let profile: ICoreWebView2Profile3 = self.profile()?.cast()?;
        let level = if strict {
            COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT
        } else {
            COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED
        };
        let res = unsafe { profile.SetPreferredTrackingPreventionLevel(level) };
        res
    }

    pub fn set_background(&self, a: u8, r: u8, g: u8, b: u8) {
        if let Ok(c2) = self.controller.cast::<ICoreWebView2Controller2>() {
            let _ = unsafe {
                c2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: a, R: r, G: g, B: b })
            };
        }
    }

    pub fn is_ok(hr: windows::core::HRESULT) -> bool {
        hr == S_OK
    }
}
