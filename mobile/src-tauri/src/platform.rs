//! What only the phone can do: post a notification, keep the process alive with
//! a foreground service, ask for permissions. On Android it calls the Kotlin
//! `Alerts` object over JNI; elsewhere (tests, desktop) it records the calls.

use serde::Serialize;

#[derive(Clone, Serialize, Debug, PartialEq, Eq, Default)]
pub struct Post {
    /// Same key = replace, so a session never stacks.
    pub key: String,
    pub title: String,
    pub text: String,
    /// What the lock screen shows when the text is private.
    pub public_title: String,
    pub public_text: String,
    pub lock_visible: bool,
    pub computer: String,
    pub ws: String,
    pub session: String,
    /// Permission request an Allow/Deny button answers; empty = no buttons.
    pub req: String,
}

#[cfg(target_os = "android")]
mod imp {
    use super::Post;
    use jni::objects::{GlobalRef, JObject, JString, JValue};
    use jni::{JNIEnv, JavaVM};
    use std::sync::OnceLock;

    struct Ctx {
        vm: JavaVM,
        app: GlobalRef,
        class: GlobalRef,
    }
    static CTX: OnceLock<Ctx> = OnceLock::new();

    /// Called once from `setup`, on a thread the JVM knows. Keeps the
    /// *application* context (it outlives the activity) and the Kotlin class.
    pub fn init() {
        let c = ndk_context::android_context();
        let Ok(vm) = (unsafe { JavaVM::from_raw(c.vm().cast()) }) else { return };
        let Ok(mut env) = vm.attach_current_thread() else { return };
        let act = unsafe { JObject::from_raw(c.context().cast()) };
        let r: jni::errors::Result<(GlobalRef, GlobalRef)> = (|| {
            let app = env.call_method(&act, "getApplicationContext", "()Landroid/content/Context;", &[])?.l()?;
            let loader = env.call_method(&app, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?.l()?;
            let name = env.new_string("com.zico.playdown.mobile.Alerts")?;
            let class = env
                .call_method(&loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&name)])?
                .l()?;
            Ok((env.new_global_ref(app)?, env.new_global_ref(class)?))
        })();
        drop(env);
        if let Ok((app, class)) = r {
            let _ = CTX.set(Ctx { vm, app, class });
        }
    }

    fn call<R>(f: impl FnOnce(&mut JNIEnv, &Ctx) -> jni::errors::Result<R>) -> Option<R> {
        let c = CTX.get()?;
        let mut env = c.vm.attach_current_thread().ok()?;
        let r = f(&mut env, c);
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
            return None;
        }
        r.ok()
    }

    fn statics<'l>(env: &mut JNIEnv<'l>, c: &Ctx, name: &str, sig: &str, args: &[JValue]) -> jni::errors::Result<jni::objects::JValueOwned<'l>> {
        let cls = jni::objects::JClass::from(env.new_local_ref(c.class.as_obj())?);
        env.call_static_method(&cls, name, sig, args)
    }

    pub fn post(p: &Post) {
        let json = serde_json::to_string(p).unwrap_or_default();
        call(|env, c| {
            let s = env.new_string(json)?;
            let app = c.app.as_obj();
            statics(env, c, "post", "(Landroid/content/Context;Ljava/lang/String;)V", &[JValue::Object(app), JValue::Object(&s)])?;
            Ok(())
        });
    }

    pub fn cancel(key: &str) {
        call(|env, c| {
            let s = env.new_string(key)?;
            statics(env, c, "cancel", "(Landroid/content/Context;Ljava/lang/String;)V", &[JValue::Object(c.app.as_obj()), JValue::Object(&s)])?;
            Ok(())
        });
    }

    pub fn service(on: bool, text: &str) {
        call(|env, c| {
            let s = env.new_string(text)?;
            statics(env, c, "service", "(Landroid/content/Context;ZLjava/lang/String;)V", &[JValue::Object(c.app.as_obj()), JValue::Bool(on as u8), JValue::Object(&s)])?;
            Ok(())
        });
    }

    fn text_call(name: &str, arg: &str) -> Option<String> {
        call(|env, c| {
            let a = env.new_string(arg)?;
            let r = statics(env, c, name, "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;", &[JValue::Object(c.app.as_obj()), JValue::Object(&a)])?.l()?;
            if r.is_null() {
                return Ok(None);
            }
            let s: String = env.get_string(&JString::from(r))?.into();
            Ok(Some(s))
        })
        .flatten()
    }
    /// Wrap / unwrap a secret with the Android Keystore key.
    pub fn seal(plain: &str) -> Option<String> {
        text_call("seal", plain)
    }
    pub fn unseal(boxed: &str) -> Option<String> {
        text_call("unseal", boxed)
    }

    pub fn bars(color: i32, light: bool) {
        call(|env, c| {
            statics(env, c, "bars", "(Landroid/content/Context;IZ)V", &[JValue::Object(c.app.as_obj()), JValue::Int(color), JValue::Bool(light as u8)])?;
            Ok(())
        });
    }

    fn flag(name: &str) -> bool {
        call(|env, c| statics(env, c, name, "(Landroid/content/Context;)Z", &[JValue::Object(c.app.as_obj())])?.z()).unwrap_or(false)
    }
    pub fn can_notify() -> bool {
        flag("canNotify")
    }
    pub fn app_visible() -> bool {
        flag("appVisible")
    }
    pub fn request_notify() {
        flag("requestNotify");
    }
    pub fn battery_settings() {
        flag("batterySettings");
    }
    pub fn battery_unrestricted() -> bool {
        flag("batteryUnrestricted")
    }

    fn js(env: &mut JNIEnv, s: &JString) -> String {
        env.get_string(s).map(|x| x.into()).unwrap_or_default()
    }

    /// A button on a notification was pressed.
    #[no_mangle]
    pub extern "system" fn Java_com_zico_playdown_mobile_Alerts_nativeAction<'a>(
        mut env: JNIEnv<'a>, _c: jni::objects::JClass<'a>, computer: JString<'a>, session: JString<'a>, req: JString<'a>, act: JString<'a>,
    ) {
        let (a, b, c, d) = (js(&mut env, &computer), js(&mut env, &session), js(&mut env, &req), js(&mut env, &act));
        crate::on_action(a, b, c, d);
    }

    /// The user tapped a notification (or the app was opened from one).
    #[no_mangle]
    pub extern "system" fn Java_com_zico_playdown_mobile_Alerts_nativeOpen<'a>(
        mut env: JNIEnv<'a>, _c: jni::objects::JClass<'a>, computer: JString<'a>, ws: JString<'a>, session: JString<'a>,
    ) {
        let (a, b, c) = (js(&mut env, &computer), js(&mut env, &ws), js(&mut env, &session));
        crate::on_open(a, b, c);
    }
}

#[cfg(not(target_os = "android"))]
mod imp {
    use super::Post;
    use std::sync::Mutex;

    pub static POSTED: Mutex<Vec<Post>> = Mutex::new(Vec::new());
    pub static SERVICE: Mutex<Option<String>> = Mutex::new(None);

    pub fn init() {}
    pub fn post(p: &Post) {
        eprintln!("[notify] {} | {} | req={}", p.title, p.text, p.req);
        POSTED.lock().unwrap().push(p.clone());
    }
    pub fn cancel(_key: &str) {}
    pub fn service(on: bool, text: &str) {
        *SERVICE.lock().unwrap() = if on { Some(text.to_string()) } else { None };
    }
    pub fn can_notify() -> bool {
        true
    }
    pub fn app_visible() -> bool {
        false
    }
    pub fn request_notify() {}
    pub fn bars(_color: i32, _light: bool) {}
    pub fn seal(_plain: &str) -> Option<String> {
        None
    }
    pub fn unseal(_boxed: &str) -> Option<String> {
        None
    }
    pub fn battery_settings() {}
    pub fn battery_unrestricted() -> bool {
        true
    }
}

pub use imp::*;
