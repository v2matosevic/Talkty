//! C ABI of whisper.cpp 1.8.2 (MIT). Check the runtime version *before*
//! exchanging any ABI-dependent structure. One owner per decoder, on the worker.
use anyhow::{Context, Result, ensure};
use libloading::Library;
use std::{
    ffi::{CStr, CString, c_char, c_void},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use talkty_core::{Backend, text};

type Ptr = *mut c_void;
#[repr(C)]
struct ContextParams {
    gpu: u8,
    flash: u8,
    device: i32,
    dtw: u8,
    preset: i32,
    top: i32,
    heads_count: usize,
    heads: Ptr,
    memory: usize,
}
#[repr(C)]
struct Params {
    strategy: i32,
    threads: i32,
    max_ctx: i32,
    offset: i32,
    duration: i32,
    translate: u8,
    no_context: u8,
    no_timestamps: u8,
    single: u8,
    special: u8,
    progress: u8,
    realtime: u8,
    timestamps: u8,
    token_ts: u8,
    threshold: f32,
    sum_threshold: f32,
    max_len: i32,
    split: u8,
    max_tokens: i32,
    debug: u8,
    audio_ctx: i32,
    tdrz: u8,
    suppress: Ptr,
    prompt: *const c_char,
    carry: u8,
    tokens: Ptr,
    token_count: i32,
    language: *const c_char,
    detect: u8,
    blank: u8,
    suppress_nst: u8,
    temperature: f32,
    initial_ts: f32,
    length_penalty: f32,
    temp_inc: f32,
    entropy: f32,
    logprob: f32,
    no_speech: f32,
    best_of: i32,
    beam_size: i32,
    patience: f32,
    new_seg: Option<unsafe extern "C" fn(Ptr, Ptr, i32, Ptr)>,
    new_seg_data: Ptr,
    progress_fn: Ptr,
    progress_data: Ptr,
    begin: Ptr,
    begin_data: Ptr,
    abort: Option<unsafe extern "C" fn(Ptr) -> bool>,
    abort_data: Ptr,
    logits: Ptr,
    logits_data: Ptr,
    grammar: Ptr,
    grammar_count: usize,
    rule: usize,
    grammar_penalty: f32,
    vad: u8,
    vad_path: Ptr,
    vad_threshold: f32,
    vad_min_speech: i32,
    vad_min_silence: i32,
    vad_max_speech: f32,
    vad_pad: i32,
    vad_overlap: f32,
}
unsafe extern "C" fn abort(ptr: Ptr) -> bool {
    // SAFETY: the decode borrows the flag through the synchronous whisper_full call.
    unsafe { (*ptr.cast::<AtomicBool>()).load(Ordering::Acquire) }
}
pub fn threads() -> i32 {
    (std::thread::available_parallelism().map_or(4, usize::from) / 2).clamp(1, 8) as i32
}

struct FirstSegment {
    read: unsafe extern "C" fn(Ptr, i32) -> *const c_char,
    emit: fn(String),
    sent: AtomicBool,
}
unsafe extern "C" fn on_segment(_ctx: Ptr, state: Ptr, n: i32, user: Ptr) {
    if state.is_null() || user.is_null() || n <= 0 {
        return;
    }
    // SAFETY: whisper_full owns the provided state and keeps it alive for
    // the callback. Copy the first committed ASR segment inside the callback.
    let first = unsafe { &*user.cast::<FirstSegment>() };
    if first.sent.swap(true, Ordering::AcqRel) {
        return;
    }
    let ptr = unsafe { (first.read)(state, 0) };
    if !ptr.is_null() {
        let text = unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .trim()
            .to_owned();
        if !text.is_empty() {
            let _ = std::panic::catch_unwind(|| (first.emit)(text));
        }
    }
}
pub struct Whisper {
    ctx: Ptr,
    free: unsafe extern "C" fn(Ptr),
    lib: Library,
    _deps: Vec<Library>,
}
impl Drop for Whisper {
    fn drop(&mut self) {
        unsafe { (self.free)(self.ctx) }
    }
}

impl Whisper {
    /// Language of the latest decode, detected or requested.
    pub fn language(&self) -> Option<String> {
        // SAFETY: the context outlives both calls. whisper_lang_str returns a
        // static string, or null for an unknown identifier.
        unsafe {
            let id = self
                .lib
                .get::<unsafe extern "C" fn(Ptr) -> i32>(b"whisper_full_lang_id")
                .ok()?(self.ctx);
            let name = self
                .lib
                .get::<unsafe extern "C" fn(i32) -> *const c_char>(b"whisper_lang_str")
                .ok()?(id);
            (!name.is_null()).then(|| CStr::from_ptr(name).to_string_lossy().into_owned())
        }
    }
    pub fn open(root: &Path, model: &Path, backend: Backend) -> Result<Self> {
        ensure!(
            model.is_file(),
            "Model file not found. Download it on the Models page."
        );
        let mut deps = Vec::new();
        let folder = match backend {
            Backend::Cuda => {
                for dll in ["cublasLt64_13.dll", "cublas64_13.dll", "cudart64_13.dll"] {
                    deps.push(super::load(&root.join(dll))?)
                }
                "cuda/win-x64"
            }
            Backend::Vulkan => "vulkan/win-x64",
            Backend::Cpu => "win-x64",
            Backend::Auto => anyhow::bail!("Resolve automatic selection before loading"),
        };
        let dir = root.join("runtimes").join(folder);
        for dll in ["ggml-base-whisper.dll", "ggml-cpu-whisper.dll"] {
            deps.push(super::load(&dir.join(dll))?)
        }
        if backend != Backend::Cpu {
            let name = if backend == Backend::Cuda {
                "ggml-cuda-whisper.dll"
            } else {
                "ggml-vulkan-whisper.dll"
            };
            deps.push(super::load(&dir.join(name))?)
        }
        deps.push(super::load(&dir.join("ggml-whisper.dll"))?);
        let lib = super::load(&dir.join("whisper.dll"))?;
        let model = CString::new(model.to_str().context("Unsupported model path")?)?;
        // SAFETY: trusted pinned runtime, symbols match whisper.h. Libraries are held
        // through the last call including whisper_free. Context is never shared.
        unsafe {
            let version = lib.get::<unsafe extern "C" fn() -> *const c_char>(b"whisper_version")?;
            ensure!(
                CStr::from_ptr(version()).to_bytes() == b"1.8.2",
                "Incompatible Whisper runtime (expected 1.8.2)"
            );
            let mut params = lib.get::<unsafe extern "C" fn() -> ContextParams>(
                b"whisper_context_default_params",
            )?();
            params.gpu = (backend != Backend::Cpu) as u8;
            params.flash = (backend == Backend::Cuda) as u8;
            let free = *lib.get(b"whisper_free")?;
            let ctx = lib.get::<unsafe extern "C" fn(*const c_char, ContextParams) -> Ptr>(
                b"whisper_init_from_file_with_params",
            )?(model.as_ptr(), params);
            ensure!(!ctx.is_null(), "Cannot open this model with {backend:?}");
            Ok(Self {
                ctx,
                free,
                lib,
                _deps: deps,
            })
        }
    }
    pub fn decode(
        &mut self,
        pcm: &[i16],
        language: &str,
        prompt: &str,
        beam: bool,
        cancel: &AtomicBool,
    ) -> Result<String> {
        self.decode_with_first(pcm, language, prompt, beam, cancel, None)
    }
    pub fn decode_with_first(
        &mut self,
        pcm: &[i16],
        language: &str,
        prompt: &str,
        beam: bool,
        cancel: &AtomicBool,
        emit: Option<fn(String)>,
    ) -> Result<String> {
        ensure!(!pcm.is_empty(), "No audio samples");
        let lang = CString::new(language)?;
        let prompt = CString::new(prompt)?;
        let samples: Vec<_> = pcm.iter().map(|&x| x as f32 / 32768.).collect();
        // SAFETY: strings, input and cancellation flag outlive synchronous decode.
        // Segment strings are copied before the next decode can invalidate them.
        unsafe {
            let mut params = self
                .lib
                .get::<unsafe extern "C" fn(i32) -> Params>(b"whisper_full_default_params")?(
                i32::from(beam),
            );
            let first;
            if let Some(emit) = emit {
                first = FirstSegment {
                    read: *self.lib.get(b"whisper_full_get_segment_text_from_state")?,
                    emit,
                    sent: AtomicBool::new(false),
                };
                params.new_seg = Some(on_segment);
                params.new_seg_data = std::ptr::from_ref(&first).cast_mut().cast();
            }
            params.threads = threads();
            params.language = lang.as_ptr();
            if !prompt.as_bytes().is_empty() {
                params.prompt = prompt.as_ptr()
            }
            params.best_of = 1;
            params.beam_size = 5;
            params.no_context = 1;
            params.progress = 0;
            params.realtime = 0;
            params.timestamps = 0;
            params.temperature = 0.;
            params.temp_inc = 0.2;
            params.abort = Some(abort);
            params.abort_data = std::ptr::from_ref(cancel).cast_mut().cast();
            let run = self
                .lib
                .get::<unsafe extern "C" fn(Ptr, Params, *const f32, i32) -> i32>(
                    b"whisper_full",
                )?;
            let status = run(
                self.ctx,
                params,
                samples.as_ptr(),
                samples.len().try_into()?,
            );
            ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
            ensure!(status == 0, "Whisper stopped with code {status}");
            let n = self
                .lib
                .get::<unsafe extern "C" fn(Ptr) -> i32>(b"whisper_full_n_segments")?(
                self.ctx
            );
            let segment = self
                .lib
                .get::<unsafe extern "C" fn(Ptr, i32) -> *const c_char>(
                    b"whisper_full_get_segment_text",
                )?;
            let mut parts = Vec::new();
            for i in 0..n {
                let p = segment(self.ctx, i);
                ensure!(!p.is_null(), "Missing segment");
                parts.push(CStr::from_ptr(p).to_string_lossy().into_owned())
            }
            Ok(text::join(&parts))
        }
    }
}
