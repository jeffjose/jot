//! What the mobile client asks of the system it runs on: the clipboard,
//! and opening a link. On Android, through Java (ClipboardManager, an
//! ACTION_VIEW intent); on the desktop, arboard and xdg-open.

#[cfg(target_os = "android")]
pub static ANDROID: std::sync::OnceLock<winit::platform::android::activity::AndroidApp> = std::sync::OnceLock::new();

#[cfg(target_os = "android")]
fn with_env<T>(f: impl FnOnce(&mut jni::JNIEnv, &jni::objects::JObject) -> jni::errors::Result<T>) -> Option<T> {
    let app = ANDROID.get()?;
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let activity = unsafe { jni::objects::JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
    let out = env.with_local_frame(16, |env| f(env, &activity));
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe();
        let _ = env.exception_clear();
    }
    out.ok()
}

/// Reads an Android system property directly from libc without spawning `getprop`.
#[cfg(target_os = "android")]
pub(crate) fn android_prop(name: &std::ffi::CStr) -> Option<String> {
    extern "C" {
        fn __system_property_get(name: *const libc::c_char, value: *mut libc::c_char) -> libc::c_int;
    }
    let mut buf = [0u8; 92];
    let n = unsafe { __system_property_get(name.as_ptr(), buf.as_mut_ptr() as *mut libc::c_char) };
    if n > 0 {
        std::str::from_utf8(&buf[..n as usize]).ok().map(|s| s.to_string())
    } else {
        None
    }
}

/// Text put on the clipboard: true if it is there.
pub fn copy(text: &str) -> bool {
    #[cfg(target_os = "android")]
    {
        with_env(|env, activity| {
            let name = env.new_string("clipboard")?;
            let cm = env.call_method(activity, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[(&name).into()])?.l()?;
            let label = env.new_string("jot")?;
            let body = env.new_string(text)?;
            let clip = env.call_static_method("android/content/ClipData", "newPlainText", "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;", &[(&label).into(), (&body).into()])?.l()?;
            env.call_method(&cm, "setPrimaryClip", "(Landroid/content/ClipData;)V", &[(&clip).into()])?;
            Ok(())
        })
        .is_some()
    }
    #[cfg(not(target_os = "android"))]
    {
        arboard::Clipboard::new().and_then(|mut c| c.set_text(text.to_string())).is_ok()
    }
}

/// What the clipboard holds, as text.
pub fn paste() -> Option<String> {
    #[cfg(target_os = "android")]
    {
        with_env(|env, activity| {
            let name = env.new_string("clipboard")?;
            let cm = env.call_method(activity, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[(&name).into()])?.l()?;
            let clip = env.call_method(&cm, "getPrimaryClip", "()Landroid/content/ClipData;", &[])?.l()?;
            if clip.is_null() {
                return Ok(None);
            }
            let item = env.call_method(&clip, "getItemAt", "(I)Landroid/content/ClipData$Item;", &[0i32.into()])?.l()?;
            let seq = env.call_method(&item, "coerceToText", "(Landroid/content/Context;)Ljava/lang/CharSequence;", &[activity.into()])?.l()?;
            let s = env.call_method(&seq, "toString", "()Ljava/lang/String;", &[])?.l()?;
            let s: String = env.get_string(&s.into())?.into();
            Ok(Some(s))
        })
        .flatten()
    }
    #[cfg(not(target_os = "android"))]
    {
        arboard::Clipboard::new().and_then(|mut c| c.get_text()).ok()
    }
}

/// What the system draws over the window, in pixels: the status bar and
/// any cutout at the top, the navigation bar or the keyboard at the bottom
/// (whichever is taller), and whether the keyboard is up. None where there
/// is no such thing (the desktop).
pub fn insets() -> Option<(i32, i32, bool)> {
    #[cfg(target_os = "android")]
    {
        with_env(|env, activity| {
            let window = env.call_method(activity, "getWindow", "()Landroid/view/Window;", &[])?.l()?;
            let decor = env.call_method(&window, "getDecorView", "()Landroid/view/View;", &[])?.l()?;
            let wi = env.call_method(&decor, "getRootWindowInsets", "()Landroid/view/WindowInsets;", &[])?.l()?;
            if wi.is_null() {
                return Ok(None);
            }
            let kind = |env: &mut jni::JNIEnv, name: &str| env.call_static_method("android/view/WindowInsets$Type", name, "()I", &[]).and_then(|v| v.i());
            let bars = kind(env, "systemBars")? | kind(env, "displayCutout")?;
            let ime = kind(env, "ime")?;
            let get = |env: &mut jni::JNIEnv, mask: i32| -> jni::errors::Result<(i32, i32)> {
                let ins = env.call_method(&wi, "getInsets", "(I)Landroid/graphics/Insets;", &[mask.into()])?.l()?;
                Ok((env.get_field(&ins, "top", "I")?.i()?, env.get_field(&ins, "bottom", "I")?.i()?))
            };
            let (top, bottom) = get(env, bars)?;
            let (_, kb) = get(env, ime)?;
            Ok(Some((top, bottom.max(kb), kb > 0)))
        })
        .flatten()
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}

/// A text the app was started with (`am start --es NAME VALUE`).
pub fn intent_extra(name: &str) -> Option<String> {
    #[cfg(target_os = "android")]
    {
        with_env(|env, activity| {
            let intent = env.call_method(activity, "getIntent", "()Landroid/content/Intent;", &[])?.l()?;
            if intent.is_null() {
                return Ok(None);
            }
            let key = env.new_string(name)?;
            let v = env.call_method(&intent, "getStringExtra", "(Ljava/lang/String;)Ljava/lang/String;", &[(&key).into()])?.l()?;
            if v.is_null() {
                return Ok(None);
            }
            let s: String = env.get_string(&v.into())?.into();
            Ok(Some(s))
        })
        .flatten()
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = name;
        None
    }
}

/// The phone's model, as a machine's list of devices names it ("Pixel 10
/// Pro XL").
pub fn device_name() -> Option<String> {
    #[cfg(target_os = "android")]
    {
        with_env(|env, _| {
            let v = env.get_static_field("android/os/Build", "MODEL", "Ljava/lang/String;")?.l()?;
            if v.is_null() {
                return Ok(None);
            }
            let s: String = env.get_string(&v.into())?.into();
            Ok(Some(s))
        })
        .flatten()
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}

/// mDNS heard on Wi-Fi: Android drops multicast to an app that holds no
/// multicast lock. Held while the app runs (reach/dial.rs looks for
/// machines on this network).
pub fn hear_multicast() {
    #[cfg(target_os = "android")]
    {
        use std::sync::OnceLock;
        static HELD: OnceLock<Option<jni::objects::GlobalRef>> = OnceLock::new();
        HELD.get_or_init(|| {
            with_env(|env, activity| {
                let app = env.call_method(activity, "getApplicationContext", "()Landroid/content/Context;", &[])?.l()?;
                let wifi = env.new_string("wifi")?;
                let wm = env.call_method(&app, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[(&wifi).into()])?.l()?;
                if wm.is_null() {
                    return Ok(None);
                }
                let tag = env.new_string("jot")?;
                let lock = env.call_method(&wm, "createMulticastLock", "(Ljava/lang/String;)Landroid/net/wifi/WifiManager$MulticastLock;", &[(&tag).into()])?.l()?;
                env.call_method(&lock, "setReferenceCounted", "(Z)V", &[false.into()])?;
                env.call_method(&lock, "acquire", "()V", &[])?;
                Ok(Some(env.new_global_ref(&lock)?))
            })
            .flatten()
        });
    }
}

/// A link opened where the system opens them (the browser).
pub fn open(url: &str) -> bool {
    #[cfg(target_os = "android")]
    {
        with_env(|env, activity| {
            let s = env.new_string(url)?;
            let uri = env.call_static_method("android/net/Uri", "parse", "(Ljava/lang/String;)Landroid/net/Uri;", &[(&s).into()])?.l()?;
            let action = env.new_string("android.intent.action.VIEW")?;
            let intent = env.new_object("android/content/Intent", "(Ljava/lang/String;Landroid/net/Uri;)V", &[(&action).into(), (&uri).into()])?;
            env.call_method(&intent, "addFlags", "(I)Landroid/content/Intent;", &[0x1000_0000i32.into()])?;
            env.call_method(activity, "startActivity", "(Landroid/content/Intent;)V", &[(&intent).into()])?;
            Ok(())
        })
        .is_some()
    }
    #[cfg(not(target_os = "android"))]
    {
        std::process::Command::new("xdg-open").arg(url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().is_ok()
    }
}

/// A buzz, as Android's own controls give: `Buzz::Hold` when a long press
/// takes (a heavy click), `Buzz::Key` for a key of the key row (a tick).
#[derive(Clone, Copy)]
pub enum Buzz {
    Hold,
    Key,
}

pub fn buzz(kind: Buzz) {
    #[cfg(target_os = "android")]
    {
        // VibrationEffect's predefined clicks: EFFECT_HEAVY_CLICK, EFFECT_TICK.
        let effect = match kind {
            Buzz::Hold => 5,
            Buzz::Key => 2,
        };
        let _ = with_env(|env, activity| {
            let name = env.new_string("vibrator")?;
            let v = env.call_method(activity, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[(&name).into()])?.l()?;
            if v.is_null() {
                return Ok(());
            }
            let e = env.call_static_method("android/os/VibrationEffect", "createPredefined", "(I)Landroid/os/VibrationEffect;", &[effect.into()])?.l()?;
            env.call_method(&v, "vibrate", "(Landroid/os/VibrationEffect;)V", &[(&e).into()])?;
            Ok(())
        });
    }
    #[cfg(not(target_os = "android"))]
    let _ = kind;
}

/// The app to the background (Activity.moveTaskToBack), as Back does at
/// an app's first screen.
pub fn to_background() {
    #[cfg(target_os = "android")]
    {
        let _ = with_env(|env, activity| {
            env.call_method(activity, "moveTaskToBack", "(Z)Z", &[true.into()])?;
            Ok(())
        });
    }
}

/// Whether Android says "Copied" itself (13 and on show the clipboard's
/// own note): then the app does not say it again.
pub fn says_copied() -> bool {
    #[cfg(target_os = "android")]
    {
        use std::sync::OnceLock;
        static SDK: OnceLock<i32> = OnceLock::new();
        let sdk = *SDK.get_or_init(|| {
            android_prop(c"ro.build.version.sdk").and_then(|s| s.trim().parse().ok()).unwrap_or(0)
        });
        sdk >= 33
    }
    #[cfg(not(target_os = "android"))]
    false
}
