use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn compile(source: &str) -> Result<Vec<u8>, JsValue> {
    zeo::playground::compile(source).map_err(|diagnostics| JsValue::from_str(&diagnostics))
}

#[wasm_bindgen]
pub fn source_limit() -> usize {
    zeo::playground::SOURCE_LIMIT
}
