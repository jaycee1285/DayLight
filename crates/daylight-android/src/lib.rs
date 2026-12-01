//! Versioned JNI transport. No domain calculations or Android runtime APIs live
//! here. Opaque handles retain in-flight operations across concurrent close.
mod storage;
// Protocol 1 now lives in the shared daylight-protocol crate (2026-11-28).
use daylight_protocol as protocol;
pub use daylight_protocol::{REVISION, VERSION};

use daylight_core::engine::Engine;
use jni::{
    JNIEnv,
    objects::{JClass, JObject, JString},
    sys::{jlong, jstring},
};
use serde_json::json;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

type SharedEngine = Arc<Engine<storage::CallbackStorage>>;
static ENGINES: OnceLock<Mutex<BTreeMap<i64, SharedEngine>>> = OnceLock::new();
static NEXT_HANDLE: AtomicI64 = AtomicI64::new(1);

fn engines() -> &'static Mutex<BTreeMap<i64, SharedEngine>> {
    ENGINES.get_or_init(Default::default)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_daymob_NativeCore_open(
    mut env: JNIEnv,
    _class: JClass,
    callback: JObject,
) -> jlong {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<i64, String> {
        let storage = storage::CallbackStorage::new(&mut env, callback)?;
        let handle = NEXT_HANDLE
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map_err(|_| "Native handles exhausted")?;
        engines()
            .lock()
            .map_err(|_| "Native registry poisoned")?
            .insert(handle, Arc::new(Engine::new(storage)));
        Ok(handle)
    }));
    match result {
        Ok(Ok(handle)) => handle,
        failure => {
            let message = match failure {
                Ok(Err(error)) => error,
                _ => "Native open panicked".into(),
            };
            let _ = env.throw_new("java/lang/IllegalStateException", message);
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_daymob_NativeCore_call(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    request: JString,
) -> jstring {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<serde_json::Value, String> {
        let request: String = env
            .get_string(&request)
            .map_err(|error| error.to_string())?
            .into();
        let request = serde_json::from_str(&request).map_err(|error| error.to_string())?;
        if let Some(result) = protocol::stateless(&request) {
            return Ok(result);
        }
        let engine = engines()
            .lock()
            .map_err(|_| "Native registry poisoned")?
            .get(&handle)
            .cloned()
            .ok_or("Native handle is closed or unknown")?;
        Ok(protocol::dispatch(&engine, request))
    }));
    let response = match result {
        Ok(Ok(value)) => value,
        Ok(Err(message)) => {
            json!({"version": VERSION, "ok": false, "error": {"kind":"transport", "message":message}})
        }
        Err(_) => {
            json!({"version": VERSION, "ok": false, "error": {"kind":"panic", "message":"Native worker panicked; reopen the engine"}})
        }
    };
    match env.new_string(response.to_string()) {
        Ok(value) => value.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_daymob_NativeCore_close(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    // Dropping a GlobalRef can attach a JVM thread; do it after releasing the registry.
    let removed = engines()
        .lock()
        .ok()
        .and_then(|mut registry| registry.remove(&handle));
    drop(removed);
}
