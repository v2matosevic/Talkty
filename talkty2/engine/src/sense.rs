//! Sherpa-ONNX 1.10.31 C API. Used only by the isolated inference worker.
use anyhow::{Context, Result, ensure};
use libloading::Library;
use std::{
    ffi::{CStr, CString, c_char, c_void},
    path::Path,
};

type Str = *const c_char;
type Ptr = *mut c_void;
#[repr(C)]
#[derive(Default)]
struct Config {
    rate: i32,
    dimensions: i32,
    transducer: [Str; 3],
    paraformer: Str,
    nemo: Str,
    whisper: [Str; 4],
    tail: i32,
    tdnn: Str,
    tokens: Str,
    threads: i32,
    debug: i32,
    provider: Str,
    kind: Str,
    unit: Str,
    vocab: Str,
    tele: Str,
    sense_model: Str,
    language: Str,
    itn: i32,
    moonshine: [Str; 4],
    lm: Str,
    scale: f32,
    method: Str,
    paths: i32,
    hotwords: Str,
    score: f32,
    fsts: Str,
    fars: Str,
    blank: f32,
}
pub struct Sense {
    lib: Library,
    ctx: Ptr,
    free: unsafe extern "C" fn(Ptr),
}
impl Drop for Sense {
    fn drop(&mut self) {
        unsafe { (self.free)(self.ctx) }
    }
}
impl Sense {
    pub fn open(root: &Path, model: &Path, language: &str) -> Result<Self> {
        let path = ["model.int8.onnx", "model.onnx"]
            .iter()
            .map(|p| model.join(p))
            .find(|p| p.is_file())
            .context("SenseVoice requires model.onnx or model.int8.onnx")?;
        let tokens = model.join("tokens.txt");
        ensure!(tokens.is_file(), "Missing SenseVoice tokens");
        let model = CString::new(path.to_string_lossy().as_bytes())?;
        let tokens = CString::new(tokens.to_string_lossy().as_bytes())?;
        let language = CString::new(language)?;
        let config = Config {
            rate: 16000,
            dimensions: 80,
            tokens: tokens.as_ptr(),
            threads: super::whisper::threads(),
            provider: c"cpu".as_ptr(),
            language: language.as_ptr(),
            sense_model: model.as_ptr(),
            itn: 1,
            method: c"greedy_search".as_ptr(),
            paths: 4,
            ..Default::default()
        };
        let lib = super::load(&root.join("sherpa-onnx-c-api.dll"))?;
        // SAFETY: pinned version from the package. Create copies the configuration.
        unsafe {
            let free = *lib.get(b"SherpaOnnxDestroyOfflineRecognizer")?;
            let ctx = lib.get::<unsafe extern "C" fn(*const Config) -> Ptr>(
                b"SherpaOnnxCreateOfflineRecognizer",
            )?(&config);
            ensure!(!ctx.is_null(), "Cannot open SenseVoice");
            Ok(Self { lib, ctx, free })
        }
    }
    pub fn decode(&mut self, pcm: &[i16]) -> Result<String> {
        let data: Vec<_> = pcm.iter().map(|&x| x as f32 / 32768.).collect();
        let n = data.len().try_into()?;
        // SAFETY: resolve symbols before acquiring a stream. The text is copied
        // from the result's first field before freeing the result and stream.
        unsafe {
            let create = self
                .lib
                .get::<unsafe extern "C" fn(Ptr) -> Ptr>(b"SherpaOnnxCreateOfflineStream")?;
            let accept = self
                .lib
                .get::<unsafe extern "C" fn(Ptr, i32, *const f32, i32)>(
                    b"SherpaOnnxAcceptWaveformOffline",
                )?;
            let decode = self
                .lib
                .get::<unsafe extern "C" fn(Ptr, Ptr)>(b"SherpaOnnxDecodeOfflineStream")?;
            let result = self.lib.get::<unsafe extern "C" fn(Ptr) -> *const Str>(
                b"SherpaOnnxGetOfflineStreamResult",
            )?;
            let free = self.lib.get::<unsafe extern "C" fn(*const Str)>(
                b"SherpaOnnxDestroyOfflineRecognizerResult",
            )?;
            let close = self
                .lib
                .get::<unsafe extern "C" fn(Ptr)>(b"SherpaOnnxDestroyOfflineStream")?;
            let s = create(self.ctx);
            ensure!(!s.is_null(), "Cannot create SenseVoice stream");
            accept(s, 16000, data.as_ptr(), n);
            decode(self.ctx, s);
            let r = result(s);
            let text = if !r.is_null() && !(*r).is_null() {
                CStr::from_ptr(*r).to_string_lossy().into_owned()
            } else {
                String::new()
            };
            if !r.is_null() {
                free(r)
            }
            close(s);
            Ok(text)
        }
    }
}
