mod screen;
use std::sync::Arc;

use futures_util::future::abortable;
use js_sys::{Array, JSON, Promise, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;
use web_sys::AbortSignal;

use crate::{
    BranchHandle, Client, Command, Events, Input, Point, Reply, SandboxHandle, ServiceHandle,
    client, decode, failure,
};

#[wasm_bindgen]
pub fn open(url: String, key: Option<String>) -> Client {
    Client(Arc::new(client(url, key)))
}

#[wasm_bindgen]
impl Client {
    pub fn file_url(&self, args: &str) -> Result<String, JsValue> {
        let (id, stop, file, name) = decode(args).map_err(|e| JsError::new(&e.to_string()))?;
        Ok(self.0.file_download_url(id, stop, file, name))
    }
    pub fn artifact_url(&self, args: &str) -> Result<String, JsValue> {
        let (id,) = decode(args).map_err(|e| JsError::new(&e.to_string()))?;
        Ok(self.0.build_artifact_url(id))
    }
    pub fn changes_url(&self, args: &str) -> Result<String, JsValue> {
        let (id, export) = decode(args).map_err(|e| JsError::new(&e.to_string()))?;
        Ok(self.0.file_changes_download_url(id, export))
    }
}

fn bytes(data: &[u8]) -> JsValue {
    Uint8Array::from(data).into()
}

fn value(reply: Reply) -> Result<JsValue, JsValue> {
    Ok(match reply {
        Reply::Json(text) => JSON::parse(&text)?,
        Reply::Bytes(data) => bytes(&data),
        Reply::Frame(text, data) => Array::of2(&JSON::parse(&text)?, &bytes(&data)).into(),
        Reply::Output(code, out, err) => {
            Array::of3(&code.into(), &bytes(&out), &bytes(&err)).into()
        }
        Reply::Service(s) => ServiceHandle(Arc::new(s)).into(),
        Reply::Sandbox(s) => SandboxHandle(Arc::from(s)).into(),
        Reply::Branches(branches) => branches
            .into_iter()
            .map(|branch| JsValue::from(BranchHandle(Arc::new(branch.into()))))
            .collect::<Array>()
            .into(),
        Reply::Command(c) => Command(Arc::new(c)).into(),
        Reply::Point(p) => Point(Arc::from(p)).into(),
        Reply::Input(input) => Input(Arc::new(input)).into(),
        Reply::Events(events) => Events(Arc::new(tokio::sync::Mutex::new(events))).into(),
    })
}

pub(super) fn promise(
    signal: Option<AbortSignal>,
    future: impl Future<Output = crate::Result<Reply>> + 'static,
) -> Promise {
    future_to_promise(async move {
        let result = if let Some(signal) = signal {
            if signal.aborted() {
                return Err(signal.reason());
            }
            let (future, handle) = abortable(future);
            let abort = Closure::<dyn FnMut()>::new(move || handle.abort());
            signal.add_event_listener_with_callback("abort", abort.as_ref().unchecked_ref())?;
            let result = future.await;
            signal.remove_event_listener_with_callback("abort", abort.as_ref().unchecked_ref())?;
            result.map_err(|_| signal.reason())?
        } else {
            future.await
        };
        value(result.map_err(|error| JSON::parse(&failure(error)).unwrap())?)
    })
}

macro_rules! expose {
    ($name:ident ($ty:ty) as $this:ident { $( $method:ident ($($arg:ident:$kind:ty),*) $([$data:ident])? => $body:expr, )* }) => {
        #[wasm_bindgen::prelude::wasm_bindgen]
        pub struct $name(std::sync::Arc<$ty>);

        #[wasm_bindgen::prelude::wasm_bindgen]
        impl $name {
            $(
                pub fn $method(&self, _args:String, signal:Option<web_sys::AbortSignal>, $($data:Option<Vec<u8>>,)?) -> js_sys::Promise {
                    let $this = self.0.clone();
                    wasm::promise(signal, async move {
                        unpack!(_args, $($arg:$kind),*);
                        $body
                    })
                }
            )*
        }
    };
}

#[wasm_bindgen]
#[derive(Default)]
pub struct FrameReader(dvm_run::api::FrameDecoder);

#[wasm_bindgen]
impl FrameReader {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.0.push(bytes);
    }

    #[wasm_bindgen(getter)]
    pub fn buffered(&self) -> usize {
        self.0.buffered()
    }

    #[wasm_bindgen(js_name=next)]
    pub fn read(&mut self) -> Result<JsValue, JsValue> {
        let Some(frame) = self.0.next_frame::<serde_json::Value>() else {
            return Ok(JsValue::UNDEFINED);
        };
        let frame = frame.map_err(|e| JsError::new(&e.to_string()))?;
        let header = JSON::parse(&frame.header.to_string())?;
        let result = js_sys::Object::new();
        js_sys::Reflect::set(&result, &"header".into(), &header)?;
        js_sys::Reflect::set(&result, &"payload".into(), &bytes(&frame.payload))?;
        Ok(result.into())
    }
}

#[wasm_bindgen]
pub fn encode(header: &str, payload: &[u8]) -> Result<Vec<u8>, JsError> {
    let fields: serde_json::Map<String, serde_json::Value> = serde_json::from_str(header)?;
    Ok(dvm_run::api::encode_frame(&fields, payload))
}
