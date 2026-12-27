//! The languages the user has set in the system.

use aimer_i18n::Locale;

/// Returns the languages the user prefers, the most preferred first.
///
/// They come from the settings of the system, and on the web from those of the browser. The list is empty when it cannot be
/// read or names no language.
pub fn system_locales() -> Vec<Locale> {
    read(platform::tags())
}

/// Reads the tags of a platform, leaving out those without a language and those that are there already.
fn read(tags: Vec<String>) -> Vec<Locale> {
    let mut locales = Vec::with_capacity(tags.len());
    for locale in tags.iter().filter_map(|tag| Locale::from_platform_tag(tag)) {
        if !locales.contains(&locale) {
            locales.push(locale);
        }
    }
    locales
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod platform {
    use objc2_foundation::NSLocale;

    pub(super) fn tags() -> Vec<String> {
        NSLocale::preferredLanguages().iter().map(|tag| tag.to_string()).collect()
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};

    pub(super) fn tags() -> Vec<String> {
        let (mut count, mut length) = (0, 0);
        // SAFETY: without a buffer the call only writes how long one has to be; both pointers are to live integers.
        let known = unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, std::ptr::null_mut(), &mut length) };
        if known == 0 || length == 0 {
            return Vec::new();
        }
        let mut buffer = vec![0_u16; length as usize];
        // SAFETY: `buffer` has the `length` UTF-16 units the call is told of.
        let read = unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, buffer.as_mut_ptr(), &mut length) };
        if read == 0 {
            return Vec::new();
        }
        // Each tag ends with a zero, and so does the list.
        buffer
            .split(|unit| *unit == 0)
            .filter(|tag| !tag.is_empty())
            .map(String::from_utf16_lossy)
            .collect()
    }
}

#[cfg(target_os = "android")]
mod platform {
    use jni::objects::JString;
    use jni::{jni_sig, jni_str};

    /// `LocaleList.getDefault()`, which Android has since version 7.
    pub(super) fn tags() -> Vec<String> {
        let vm = ndk_context::android_context().vm() as *mut jni::sys::JavaVM;
        if vm.is_null() {
            return Vec::new();
        }
        // SAFETY: `ndk-context` hands out the `JavaVM` of the process, which lives as long as it does.
        let vm = unsafe { jni::JavaVM::from_raw(vm) };
        vm.attach_current_thread(|env| {
            let tags = read(env);
            if tags.is_err() {
                // One left pending would fail every later call into Java.
                env.exception_clear();
            }
            tags
        })
        .unwrap_or_default()
    }

    fn read(env: &mut jni::Env) -> Result<Vec<String>, jni::errors::Error> {
        let list = env
            .call_static_method(
                jni_str!("android/os/LocaleList"),
                jni_str!("getDefault"),
                jni_sig!("()Landroid/os/LocaleList;"),
                &[],
            )?
            .l()?;
        let tags = env
            .call_method(&list, jni_str!("toLanguageTags"), jni_sig!("()Ljava/lang/String;"), &[])?
            .l()?;
        let tags = env.cast_local::<JString>(tags)?.try_to_string(env)?;
        Ok(tags.split(',').map(str::to_owned).collect())
    }
}

#[cfg(target_arch = "wasm32")]
mod platform {
    pub(super) fn tags() -> Vec<String> {
        web_sys::window()
            .map(|window| window.navigator().languages().iter().filter_map(|tag| tag.as_string()).collect())
            .unwrap_or_default()
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "windows",
    target_os = "android",
    target_arch = "wasm32"
)))]
mod platform {
    pub(super) fn tags() -> Vec<String> {
        super::from_environment(|name| std::env::var(name).ok())
    }
}

/// The languages in the environment of a Unix process, in the order `gettext` tries them.
#[cfg(any(test, all(unix, not(any(target_vendor = "apple", target_os = "android")))))]
fn from_environment(variable: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let set = |name| variable(name).filter(|value| !value.is_empty());
    let Some(locale) = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(set) else {
        return Vec::new();
    };
    // Without a language there, `LANGUAGE` is not looked at.
    if Locale::from_platform_tag(&locale).is_none() {
        return Vec::new();
    }
    let mut tags: Vec<String> = set("LANGUAGE")
        .map(|list| list.split(':').map(str::to_owned).collect())
        .unwrap_or_default();
    tags.push(locale);
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    fn environment(variables: &[(&str, &str)]) -> Vec<String> {
        let tags = from_environment(|name| {
            variables
                .iter()
                .find_map(|(key, value)| (*key == name).then(|| (*value).to_owned()))
        });
        read(tags).iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_unix_environment_is_read_as_gettext_does() {
        assert_eq!(environment(&[("LANG", "fr_CA.UTF-8")]), ["fr-CA"]);
        assert_eq!(environment(&[("LANG", "fr_CA.UTF-8"), ("LC_ALL", "de_DE")]), ["de-DE"]);
        assert_eq!(environment(&[("LANG", "en_US"), ("LC_MESSAGES", "")]), ["en-US"]);
        assert_eq!(environment(&[("LANG", "de_AT"), ("LANGUAGE", "de_AT:de::en")]), ["de-AT", "de", "en"]);
        assert!(environment(&[("LANG", "C.UTF-8"), ("LANGUAGE", "de")]).is_empty());
        assert!(environment(&[]).is_empty());
    }

    #[test]
    fn the_system_can_be_asked() {
        // What it answers is the business of the machine; that it does not fail is ours.
        let locales = system_locales();
        println!("{locales:?}");
        #[cfg(target_os = "macos")]
        assert!(!locales.is_empty(), "macOS always has a preferred language");
    }
}
