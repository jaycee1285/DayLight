use base64::{Engine as _, engine::general_purpose::STANDARD};
use daylight_core::storage::*;
use jni::{
    JNIEnv, JavaVM,
    objects::{GlobalRef, JObject, JString, JValue},
};
use serde_json::{Value, json};

/// Callback method: storage(String): String. JSON transports metadata/errors;
/// Base64 transports exact file bytes, including malformed UTF-8.
pub struct CallbackStorage {
    vm: JavaVM,
    callback: GlobalRef,
}

impl CallbackStorage {
    pub fn new(env: &mut JNIEnv, callback: JObject) -> Result<Self, String> {
        if callback.is_null() {
            return Err("Storage callback is null".into());
        }
        Ok(Self {
            vm: env.get_java_vm().map_err(|e| e.to_string())?,
            callback: env.new_global_ref(callback).map_err(|e| e.to_string())?,
        })
    }
    fn call(&mut self, request: Value) -> Result<Value, BackendError> {
        let mut env = self
            .vm
            .attach_current_thread()
            .map_err(|e| BackendError::Io(e.to_string()))?;
        env.with_local_frame(16, |env| -> Result<Value, jni::errors::Error> {
            let arg = JObject::from(env.new_string(request.to_string())?);
            let result = env.call_method(self.callback.as_obj(), "storage", "(Ljava/lang/String;)Ljava/lang/String;", &[JValue::Object(&arg)]);
            let value = match result {
                Ok(value) => value.l()?,
                Err(error) => {
                    // Clear Java exceptions before returning into Rust; a bad
                    // callback must not poison later JNI calls.
                    let message = if env.exception_check()? {
                        let exception = env.exception_occurred()?;
                        env.exception_clear()?;
                        env.call_method(exception, "toString", "()Ljava/lang/String;", &[]).and_then(|value| value.l()).and_then(|value| env.get_string(&JString::from(value)).map(Into::<String>::into)).unwrap_or_else(|_| error.to_string())
                    } else { error.to_string() };
                    return Ok(json!({"ok":false,"error":{"kind":"io","message":message}}));
                }
            };
            if value.is_null() { return Ok(json!({"ok":false,"error":{"kind":"io","message":"Null storage response"}})); }
            let text: String = env.get_string(&JString::from(value))?.into();
            Ok(serde_json::from_str(&text).unwrap_or_else(|error| json!({"ok":false,"error":{"kind":"io","message":format!("Invalid storage response: {error}")}})))
        }).map_err(|error| BackendError::Io(error.to_string())).and_then(|response| {
            if response["ok"] == true { return Ok(response["result"].clone()); }
            let error = &response["error"];
            let message = error["message"].as_str().unwrap_or("Storage callback failed").to_owned();
            Err(match error["kind"].as_str() {
                Some("already_exists") => BackendError::AlreadyExists,
                Some("source_changed") => BackendError::SourceChanged { actual: error["actual"].as_str().and_then(|text| STANDARD.decode(text).ok()).map(|bytes| Fingerprint::of(&bytes)) },
                Some("creation_failed") => match created(&error["created"]) { Ok(created) => BackendError::CreationFailed { created, message }, Err(_) => BackendError::Io(message) },
                Some("identity") => BackendError::InvalidIdentity(message),
                _ => BackendError::Io(message),
            })
        })
    }
    fn bytes(&mut self, op: &str, id: &str) -> Result<Option<Vec<u8>>, BackendError> {
        let result = self.call(json!({"op":op,"id":id}))?;
        if result.is_null() {
            return Ok(None);
        }
        let text = result
            .as_str()
            .ok_or_else(|| BackendError::Io("Expected Base64 storage bytes".into()))?;
        STANDARD
            .decode(text)
            .map(Some)
            .map_err(|error| BackendError::Io(error.to_string()))
    }
}

fn text(value: &Value, key: &str) -> Result<String, BackendError> {
    value[key]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| BackendError::InvalidIdentity(format!("Missing {key} in storage identity")))
}
fn created(value: &Value) -> Result<CreatedDocument, BackendError> {
    Ok(CreatedDocument {
        logical_id: text(value, "logical_id")?,
        id: text(value, "id")?,
        filename: text(value, "filename")?,
    })
}
impl DocumentStorage for CallbackStorage {
    fn replacement_mode(&self) -> ReplacementMode {
        ReplacementMode::RecoverableOverwrite
    }
    fn read(&mut self, id: &str) -> Result<Option<Vec<u8>>, BackendError> {
        self.bytes("read", id)
    }
    fn backup(&mut self, id: &str, original: &[u8]) -> Result<RecoveryCopy, BackendError> {
        let result = self.call(json!({"op":"backup","id":id,"bytes":STANDARD.encode(original)}))?;
        Ok(RecoveryCopy {
            location: result
                .as_str()
                .ok_or_else(|| BackendError::Io("Expected recovery ID".into()))?
                .into(),
        })
    }
    fn read_backup(&mut self, copy: &RecoveryCopy) -> Result<Vec<u8>, BackendError> {
        self.bytes("read_backup", &copy.location)?
            .ok_or_else(|| BackendError::Io("Recovery object missing".into()))
    }
    fn replace(
        &mut self,
        id: &str,
        expected: &[u8],
        replacement: &[u8],
    ) -> Result<(), BackendError> {
        self.call(json!({"op":"replace","id":id,"expected":STANDARD.encode(expected),"bytes":STANDARD.encode(replacement)})).map(|_| ())
    }
    fn create_new(
        &mut self,
        filename: &str,
        content: &[u8],
    ) -> Result<CreatedDocument, BackendError> {
        created(
            &self.call(
                json!({"op":"create","filename":filename,"bytes":STANDARD.encode(content)}),
            )?,
        )
    }
}
impl VaultStorage for CallbackStorage {
    fn list(&mut self) -> Result<Vec<ListedDocument>, BackendError> {
        let response = self.call(json!({"op":"list"}))?;
        response
            .as_array()
            .ok_or_else(|| BackendError::Io("Expected complete listing array".into()))?
            .iter()
            .map(|entry| {
                Ok(ListedDocument {
                    logical_id: text(entry, "logical_id")?,
                    storage_id: text(entry, "storage_id")?,
                    filename: text(entry, "filename")?,
                })
            })
            .collect()
    }
}
