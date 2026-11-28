//! Keep macOS 27's "Write with Siri" / Writing Tools bubble off the terminal.
//!
//! xterm.js types through a hidden textarea, so WebKit treats the pane as a
//! text field and floats the Siri glyph over it. HTML attributes don't reach
//! this, and `WKWebViewConfiguration.writingToolsBehavior = .none` is ignored
//! on macOS 27 (WebKit bug 327446). What works: answer NO to
//! `allowsWritingToolsAffordance` on wry's WKWebView subclass (`WryWebView`),
//! leaving WKWebView itself untouched.

/// `webview` is the live WKWebView (wry's subclass); its class is patched,
/// so every webview of that class is covered. wry's class name is generated
/// by objc2, so it's taken from the instance rather than looked up by name.
#[cfg(target_os = "macos")]
pub fn disable_affordance(webview: *mut std::ffi::c_void) -> Result<String, String> {
    use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
    use objc2::sel;

    extern "C-unwind" fn no(_this: *mut AnyObject, _cmd: Sel) -> Bool {
        Bool::NO
    }

    if webview.is_null() {
        return Err("no webview".into());
    }
    // SAFETY: `webview` is a live Objective-C object pointer from wry.
    let cls: &AnyClass = unsafe { (*(webview as *const AnyObject)).class() };
    if cls.name().to_bytes() == b"WKWebView" {
        return Err("refusing to patch WKWebView itself".into());
    }
    // KVO swaps the instance's class for an NSKVONotifying_ subclass; patch
    // that and wry's real class beneath it.
    let mut targets = vec![cls];
    if cls.name().to_string_lossy().contains("NSKVONotifying_") {
        if let Some(sup) = cls.superclass() {
            targets.push(sup);
        }
    }
    for c in &targets {
        if c.name().to_bytes() == b"WKWebView" {
            continue;
        }
        // SAFETY: replaces one BOOL-returning, argument-less instance method
        // on wry's subclass; the IMP matches the `B@:` signature.
        unsafe {
            let imp: Imp =
                std::mem::transmute(no as extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool);
            objc2::ffi::class_replaceMethod(
                *c as *const AnyClass as *mut AnyClass,
                sel!(allowsWritingToolsAffordance),
                imp,
                c"B@:".as_ptr(),
            );
        }
    }
    let cls = *targets.last().unwrap();
    Ok(cls.name().to_string_lossy().into_owned())
}

#[cfg(not(target_os = "macos"))]
pub fn disable_affordance(_webview: *mut std::ffi::c_void) -> Result<String, String> {
    Ok(String::new())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn null_webview_is_an_error_not_a_crash() {
        assert!(super::disable_affordance(std::ptr::null_mut()).is_err());
    }
}
