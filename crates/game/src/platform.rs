use crate::{Preferences, history::History};
use std::sync::Mutex;

pub enum Event {
    #[cfg_attr(
        not(any(target_os = "android", target_os = "ios", target_arch = "wasm32")),
        allow(dead_code)
    )]
    Text(Option<String>),
    #[cfg(target_arch = "wasm32")]
    Invitation(String),
    #[cfg(target_arch = "wasm32")]
    Copied(bool),
    Microphone(bool),
    Network(bool),
}

static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());

pub fn take_events() -> Vec<Event> {
    std::mem::take(&mut *EVENTS.lock().unwrap())
}

fn emit(event: Event) {
    EVENTS.lock().unwrap().push(event);
}

#[cfg(not(target_arch = "wasm32"))]
static DATA: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

#[cfg(not(target_arch = "wasm32"))]
fn data_dir() -> Option<std::path::PathBuf> {
    DATA.get()
        .cloned()
        .or_else(|| dirs::data_local_dir().map(|p| p.join("games-for-two")))
}

pub fn load() -> Preferences {
    #[cfg(not(target_arch = "wasm32"))]
    {
        data_dir()
            .and_then(|p| std::fs::read(p.join("profiles.json")).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }
    #[cfg(target_arch = "wasm32")]
    {
        browser_storage()
            .and_then(|store| store.get_item("duet.preferences").ok().flatten())
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default()
    }
}

#[cfg(target_arch = "wasm32")]
fn browser_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

#[cfg(target_arch = "wasm32")]
fn save_browser(key: &str, data: &impl serde::Serialize) -> anyhow::Result<()> {
    let storage =
        browser_storage().ok_or_else(|| anyhow::anyhow!("Хранилище браузера недоступно"))?;
    storage
        .set_item(key, &serde_json::to_string(data)?)
        .map_err(|_| anyhow::anyhow!("Хранилище браузера недоступно или заполнено"))
}

#[cfg(not(target_arch = "wasm32"))]
fn save_data(name: &str, data: &impl serde::Serialize) -> anyhow::Result<()> {
    use std::io::Write;
    let dir = data_dir().ok_or_else(|| anyhow::anyhow!("Каталог настроек недоступен"))?;
    std::fs::create_dir_all(&dir)?;
    let temp = dir.join(format!("{name}.new"));
    let mut file = std::fs::File::create(&temp)?;
    file.write_all(&serde_json::to_vec(data)?)?;
    file.sync_all()?;
    std::fs::rename(temp, dir.join(name))?;
    Ok(())
}

pub fn save(preferences: &Preferences) -> anyhow::Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    return save_data("profiles.json", preferences);
    #[cfg(target_arch = "wasm32")]
    save_browser("duet.preferences", preferences)
}

pub fn load_history() -> History {
    #[cfg(not(target_arch = "wasm32"))]
    let bytes = data_dir().and_then(|dir| std::fs::read(dir.join("history.json")).ok());
    #[cfg(target_arch = "wasm32")]
    let bytes = browser_storage()
        .and_then(|store| store.get_item("duet.history").ok().flatten())
        .map(String::into_bytes);
    bytes
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save_history(history: &History) -> anyhow::Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    return save_data("history.json", history);
    #[cfg(target_arch = "wasm32")]
    save_browser("duet.history", history)
}

pub fn unix_ms() -> u64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn invite() -> Option<String> {
    #[cfg(target_arch = "wasm32")]
    {
        return web_sys::window()?
            .location()
            .href()
            .ok()
            .filter(|url| duet_protocol::InviteLink::parse(url).is_some());
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::args()
            .nth(1)
            .filter(|url| duet_protocol::InviteLink::parse(url).is_some())
    }
}

pub fn seed() -> u64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        rand::random()
    }
    #[cfg(target_arch = "wasm32")]
    {
        (js_sys::Math::random() * u64::MAX as f64) as u64
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios", target_arch = "wasm32")))]
pub fn prompt(_title: &str, _value: &str) -> bool {
    false
}

#[cfg(target_arch = "wasm32")]
pub fn prompt(title: &str, value: &str) -> bool {
    let answer = web_sys::window().and_then(|window| {
        window
            .prompt_with_message_and_default(title, value)
            .ok()
            .flatten()
    });
    emit(Event::Text(answer));
    true
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn microphone() {
    emit(Event::Microphone(true));
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn network() {
    emit(Event::Network(true));
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub use mobile::*;

#[cfg(not(any(target_os = "android", target_os = "ios", target_arch = "wasm32")))]
pub fn copy(value: &str) -> bool {
    static CLIPBOARD: std::sync::OnceLock<Mutex<Option<arboard::Clipboard>>> =
        std::sync::OnceLock::new();
    CLIPBOARD
        .get_or_init(|| Mutex::new(arboard::Clipboard::new().ok()))
        .lock()
        .unwrap()
        .as_mut()
        .is_some_and(|clipboard| clipboard.set_text(value).is_ok())
}
#[cfg(target_arch = "wasm32")]
pub fn copy(value: &str) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let clipboard = window.navigator().clipboard();
    if !window.is_secure_context() || clipboard.is_undefined() {
        let _ = window.prompt_with_message_and_default("Ссылка на комнату", value);
        return;
    }
    let pending = clipboard.write_text(value);
    let value = value.to_owned();
    wasm_bindgen_futures::spawn_local(async move {
        let copied = wasm_bindgen_futures::JsFuture::from(pending).await.is_ok();
        if !copied {
            let _ = window.prompt_with_message_and_default("Ссылка на комнату", &value);
        }
        emit(Event::Copied(copied));
    });
}
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn scan() -> bool {
    false
}

#[cfg(target_os = "android")]
mod mobile {
    use super::*;
    use jni::{
        JNIEnv, JavaVM,
        objects::{JObject, JString, JValue},
        sys::{jboolean, jobject},
    };

    fn activity_call(name: &str, signature: &str, args: &[&str]) -> bool {
        let Some(activity) = bevy::android::ANDROID_APP.get() else {
            return false;
        };
        let Ok(vm) = (unsafe { JavaVM::from_raw(activity.vm_as_ptr().cast()) }) else {
            return false;
        };
        let Ok(mut env) = vm.attach_current_thread() else {
            return false;
        };
        let activity = unsafe { JObject::from_raw(activity.activity_as_ptr() as jobject) };
        let Ok(strings) = args
            .iter()
            .map(|value| env.new_string(value))
            .collect::<Result<Vec<_>, _>>()
        else {
            return false;
        };
        let values = strings
            .iter()
            .map(|string| JValue::Object(string.as_ref()))
            .collect::<Vec<_>>();
        let ok = env.call_method(&activity, name, signature, &values).is_ok();
        if !ok {
            let _ = env.exception_clear();
        }
        ok
    }

    pub fn prompt(title: &str, value: &str) -> bool {
        activity_call(
            "showInput",
            "(Ljava/lang/String;Ljava/lang/String;)V",
            &[title, value],
        )
    }
    pub fn scan() -> bool {
        activity_call("scanInvite", "()V", &[])
    }
    pub fn copy(value: &str) -> bool {
        activity_call("copyInvite", "(Ljava/lang/String;)V", &[value])
    }
    pub fn microphone() {
        if !activity_call("askMicrophone", "()V", &[]) {
            emit(Event::Microphone(false));
        }
    }
    pub fn network() {
        if !activity_call("askNetwork", "()V", &[]) {
            emit(Event::Network(false));
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_f1uctus_duet_MainActivity_nativePath(
        mut env: JNIEnv,
        _this: JObject,
        path: JString,
    ) {
        if let Ok(value) = env.get_string(&path) {
            let value: String = value.into();
            let _ = DATA.set(value.into());
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_f1uctus_duet_MainActivity_nativeText(
        mut env: JNIEnv,
        _this: JObject,
        text: JString,
    ) {
        emit(Event::Text(env.get_string(&text).ok().map(Into::into)));
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_f1uctus_duet_MainActivity_nativeMic(
        _env: JNIEnv,
        _this: JObject,
        allowed: jboolean,
    ) {
        emit(Event::Microphone(allowed != 0));
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_f1uctus_duet_MainActivity_nativeNetwork(
        _env: JNIEnv,
        _this: JObject,
        allowed: jboolean,
    ) {
        emit(Event::Network(allowed != 0));
    }
}

#[cfg(target_os = "ios")]
mod mobile {
    use super::*;
    use std::ffi::{CStr, CString, c_char};
    unsafe extern "C" {
        fn duet_show_input(title: *const c_char, value: *const c_char);
        fn duet_scan_invite();
        fn duet_copy_invite(value: *const c_char);
        fn duet_ask_microphone();
        pub fn duet_release_audio_session();
    }
    pub fn prompt(title: &str, value: &str) -> bool {
        let (Ok(title), Ok(value)) = (CString::new(title), CString::new(value)) else {
            return false;
        };
        unsafe { duet_show_input(title.as_ptr(), value.as_ptr()) };
        true
    }
    pub fn scan() -> bool {
        unsafe { duet_scan_invite() };
        true
    }
    pub fn copy(value: &str) -> bool {
        let Ok(value) = CString::new(value) else {
            return false;
        };
        unsafe { duet_copy_invite(value.as_ptr()) };
        true
    }
    pub fn microphone() {
        unsafe { duet_ask_microphone() };
    }
    pub fn network() {
        emit(Event::Network(true));
    }

    unsafe fn read(value: *const c_char) -> Option<String> {
        if value.is_null() {
            None
        } else {
            unsafe { CStr::from_ptr(value) }
                .to_str()
                .ok()
                .map(str::to_owned)
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn duet_set_data_dir(value: *const c_char) {
        if let Some(value) = unsafe { read(value) } {
            let _ = DATA.set(value.into());
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn duet_input_result(value: *const c_char) {
        emit(Event::Text(unsafe { read(value) }));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn duet_microphone_result(allowed: bool) {
        emit(Event::Microphone(allowed));
    }
}

#[cfg(target_arch = "wasm32")]
pub fn watch_invitations() {
    use wasm_bindgen::{JsCast, closure::Closure};
    if let Some(window) = web_sys::window() {
        let on_change = Closure::<dyn FnMut(web_sys::Event)>::new(|_| {
            if let Some(url) = invite() {
                emit(Event::Invitation(url));
            }
        });
        if window
            .add_event_listener_with_callback("hashchange", on_change.as_ref().unchecked_ref())
            .is_ok()
        {
            on_change.forget();
        }
    }
}
