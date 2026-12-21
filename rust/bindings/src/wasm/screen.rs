use super::{JSON, JsError, JsValue, bytes, wasm_bindgen};
use dvm_run::{DesktopInput, screen};
use serde_json::json;

#[wasm_bindgen]
pub fn encode_desktop_input(input: &str) -> Result<Vec<u8>, JsError> {
    Ok(serde_json::from_str::<DesktopInput>(input)?.encode()?)
}

#[wasm_bindgen]
pub fn film_format() -> u32 {
    screen::FILM_FORMAT
}

fn patch(screen: &screen::Screen) -> Result<JsValue, JsValue> {
    let changed = screen
        .changed()
        .map_or_else(|| json!("all"), |r| json!({"from":r.start,"to":r.end}));
    let picture = match screen.changed_rows() {
        Ok(None) => json!({"kind":"none","changed":changed}),
        Err(e) => json!({"kind":"refused","reason":e.to_string(),"changed":changed}),
        Ok(Some(p)) => {
            let meta = json!({"kind":"shown","width":p.width,"height":p.height,
                "bytes":screen.file().map_or(0,<[u8]>::len),"changed":changed,
                "rows":{"from":p.rows.start,"to":p.rows.end}});
            let result = JSON::parse(&meta.to_string())?;
            js_sys::Reflect::set(&result, &"rgba".into(), &bytes(&p.rgba))?;
            return Ok(result);
        }
    };
    JSON::parse(&picture.to_string())
}

#[wasm_bindgen]
pub fn decode_stop_screen(compressed: &[u8], size: u32) -> Result<JsValue, JsValue> {
    patch(&screen::Screen::from_stop(compressed, size).map_err(JsError::from)?)
}

#[wasm_bindgen]
pub fn decode_screen_file(data: Vec<u8>) -> Result<JsValue, JsValue> {
    patch(&screen::Screen::from_file(data))
}

#[wasm_bindgen]
#[derive(Default)]
pub struct LiveScreen(screen::Screen);

#[wasm_bindgen]
impl LiveScreen {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn apply(&mut self, records: &[u8]) -> Result<JsValue, JsValue> {
        self.0.apply_live(records).map_err(JsError::from)?;
        patch(&self.0)
    }

    pub fn file(&self) -> Option<Vec<u8>> {
        self.0.file().map(<[u8]>::to_vec)
    }
}

#[wasm_bindgen]
pub struct FilmHistory(screen::FilmHistory);

#[wasm_bindgen]
impl FilmHistory {
    pub fn empty() -> Self {
        Self(screen::FilmHistory::default())
    }

    #[wasm_bindgen(getter)]
    pub fn bytes(&self) -> f64 {
        self.0.bytes() as f64
    }

    #[wasm_bindgen(getter)]
    pub fn length(&self) -> usize {
        self.0.len()
    }

    pub fn through(&self, bytes: f64) -> Option<Self> {
        self.0.through(bytes as u64).map(Self)
    }
}

fn recording_ns(us: f64) -> u64 {
    let nearest = (us * 1000.).round() as u64;
    if nearest as f64 / 1000. > us {
        nearest.saturating_sub(1)
    } else {
        nearest
    }
}

#[wasm_bindgen]
pub struct Film(screen::Film);

#[wasm_bindgen]
impl Film {
    #[wasm_bindgen(constructor)]
    pub fn new(history: &FilmHistory, keep: usize) -> Self {
        Self(screen::Film::new(history.0.clone(), keep))
    }

    pub fn push(&mut self, bytes: &[u8], offset: f64) -> Result<(), JsError> {
        Ok(self.0.push(offset as u64, bytes)?)
    }

    #[wasm_bindgen(getter)]
    pub fn history(&self) -> FilmHistory {
        FilmHistory(self.0.history())
    }
    #[wasm_bindgen(getter)]
    pub fn read(&self) -> f64 {
        self.0.read() as f64
    }
    #[wasm_bindgen(getter)]
    pub fn length(&self) -> usize {
        self.0.history().len()
    }
    #[wasm_bindgen(getter)]
    pub fn kept_files(&self) -> usize {
        self.0.kept_files()
    }
    #[wasm_bindgen(getter)]
    pub fn made_until_us(&self) -> Option<f64> {
        self.0
            .history()
            .last()
            .map(|p| p.recording_ns as f64 / 1000.)
    }

    pub fn point_at(&self, us: f64) -> Result<JsValue, JsValue> {
        let Some(cut) = self.0.point_at(recording_ns(us)) else {
            return Ok(JsValue::UNDEFINED);
        };
        JSON::parse(&json!({"event":cut.event,"atUs":cut.recording_ns as f64/1000.}).to_string())
    }

    pub fn frame_at(&mut self, us: f64) -> Result<JsValue, JsValue> {
        let Some(frame) = self.0.frame_at(recording_ns(us)).map_err(JsError::from)? else {
            return Ok(JsValue::UNDEFINED);
        };
        let result=JSON::parse(&json!({"index":frame.index,"event":frame.point.event,"atUs":frame.point.recording_ns as f64/1000.}).to_string())?;
        js_sys::Reflect::set(&result, &"patch".into(), &patch(frame.screen)?)?;
        Ok(result)
    }

    pub fn file(&self) -> Option<Vec<u8>> {
        self.0.screen().file().map(<[u8]>::to_vec)
    }
}
