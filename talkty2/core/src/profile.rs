use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::LazyLock;

#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize, Deserialize, Default)]
pub enum Backend {
    #[default]
    Auto,
    Cuda,
    Vulkan,
    Cpu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Whisper,
    SenseVoice,
    Cloud,
}

pub struct Profile {
    pub name: &'static str,
    pub id: &'static str,
    pub kind: Engine,
    pub detail: &'static str,
    pub languages: &'static str,
}
const MULTI: &str = "auto en hr de bs es fr it sr sl zh ru ko ja pt tr pl ca nl ar sv id hi fi vi he uk el ms cs ro da hu ta no th ur bg lt la mi ml cy sk te fa lv bn az sw gl mr pa si km sn yo so af oc ka be tg sd gu am yi lo uz fo ht ps tk nn mt sa lb my bo tl mg as tt haw ln ha ba jw su mk et br is hy ne mn sq kk eu kn";
const MAI: &str = "auto en bs de es fr it af ar as az bg bn ca cs da el et fa fi fil gl gu he hi hu id is ja kk kn ko lt lv mk ml mr ms nb ne nl or pa pl pt ro ru sk sl sv sw ta te th tr uk ur vi yue zh";
macro_rules! catalog {
 ($($v:ident, $kind:ident, $name:literal,$id:literal,$desc:literal,$langs:expr;)+) => {
 #[derive(Debug,PartialEq,Eq,Clone,Copy,Serialize,Deserialize)]
 pub enum Model { $($v,)+ }
 impl Model{
 pub const ALL:&'static [Self]=&[$(Self::$v,)+];
 pub fn info(self)->&'static Profile{ match self {$(Self::$v=>&Profile{name:$name,id:$id,kind:Engine::$kind,detail:$desc,languages:$langs},)+}}
 }
 }
}
catalog! {
 Turbo,Whisper,"Large v3 Turbo","ggml-large-v3-turbo.bin","Balanced · 1.6 GB",MULTI;
 TurboLite,Whisper,"Turbo Q5","ggml-large-v3-turbo-q5_0.bin","Low memory · 574 MB",MULTI;
 Large,Whisper,"Large v3","ggml-large-v3.bin","Full model · 3.1 GB",MULTI;
 Mai,Cloud,"MAI Transcribe 2","microsoft/mai-transcribe-2","Clean text and vocabulary",MAI;
 Mai25,Cloud,"MAI Transcribe 2.5","microsoft/mai-transcribe-2.5","Microsoft · vocabulary hints",MAI;
 CloudTurbo,Cloud,"Whisper Turbo","openai/whisper-large-v3-turbo","Fast multilingual dictation",MULTI;
 Scribe,Cloud,"Scribe v2","elevenlabs/scribe-v2","Multilingual · ElevenLabs",MULTI;
 GptMini,Cloud,"GPT-4o Mini Transcribe","openai/gpt-4o-mini-transcribe","Compact · OpenAI",MULTI;
 Gpt,Cloud,"GPT-4o Transcribe","openai/gpt-4o-transcribe","General dictation · OpenAI",MULTI;
 CloudLarge,Cloud,"Whisper Large v3","openai/whisper-large-v3","Multilingual",MULTI;
 Qwen,Cloud,"Qwen3 ASR 1.7B","qwen/qwen3-asr-1.7b","Multilingual · Qwen","auto en zh yue ar de fr es pt id it ko ru th vi ja tr hi ms nl sv da fi pl cs fil fa el hu mk ro";
 Flash,Cloud,"Qwen Audio 3.1 Flash","qwen/qwen-audio-3.1-asr-flash","Qwen · short recordings","auto en zh ar fr de es it pt ru ja ko";
 SmallLite,Whisper,"Small Q5","ggml-small.en-q5_1.bin","English · 190 MB","en";
 Small,Whisper,"Small","ggml-small.en.bin","English · 466 MB","en";
 Tiny,Whisper,"Tiny","ggml-tiny.en.bin","English · 75 MB","en";
 Base,Whisper,"Base","ggml-base.en.bin","English · 142 MB","en";
 Medium,Whisper,"Medium","ggml-medium.en.bin","English · 1.5 GB","en";
 MediumLite,Whisper,"Medium Q5","ggml-medium.en-q5_0.bin","English · 539 MB","en";
 Distil,Whisper,"Distil Large v3","ggml-distil-large-v3.bin","English · 756 MB","en";
 Sense, SenseVoice,"SenseVoice","sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17","Chinese, English, Japanese, Korean, Cantonese","auto en zh ja ko yue";
}
impl Model {
    pub fn cloud(self) -> bool {
        self.info().kind == Engine::Cloud
    }
    pub fn supports(self, lang: &str) -> bool {
        self.info().languages.split_whitespace().any(|s| s == lang)
    }
    pub fn from_legacy(n: u64) -> Option<Self> {
        use Model::*;
        // The retired Qwen3 Flash endpoint requires a new, explicit choice.
        [
            Tiny, Base, Small, Medium, Large, Turbo, Distil, Sense, SmallLite, TurboLite,
            MediumLite, Gpt, GptMini, CloudLarge, CloudTurbo, Flash, Mai, Qwen,
        ]
        .get(n as usize)
        .copied()
        .filter(|_| n != 15)
    }
    pub fn download(self) -> Option<String> {
        let id = self.info().id;
        match self.info().kind{
 Engine::Cloud=>None,
 Engine::SenseVoice=>Some("https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17.tar.bz2".into()),
 Engine::Whisper=>{let repo=if self==Self::Distil{"distil-whisper/distil-large-v3-ggml"}else{"ggerganov/whisper.cpp"};
 Some(format!("https://huggingface.co/{repo}/resolve/main/{id}"))}
 }
    }
}

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Dictionary {
    pub terms: Vec<String>,
    /// Built-in words explicitly promoted to the personal hint budget.
    pub priority: Vec<String>,
    pub replace: BTreeMap<String, String>,
    pub exact: Vec<String>,
}
impl Dictionary {
    pub fn personal(&self, term: &str) -> bool {
        crate::vocabulary::custom(term)
            || self.priority.iter().any(|w| w.eq_ignore_ascii_case(term))
    }
    pub fn set_rule(&mut self, key: &str, value: &str, old: Option<&str>) -> Result<()> {
        let (key, value) = (key.trim(), value.trim());
        ensure!(
            !key.is_empty()
                && !value.is_empty()
                && !key.starts_with('!')
                && !key.contains(['=', '\r', '\n'])
                && !key.contains("->")
                && !value.contains(['\n', '\r']),
            "Enter a phrase and its spelling"
        );
        let folded = key.to_lowercase();
        self.replace
            .retain(|name, _| Some(name.as_str()) != old && name.to_lowercase() != folded);
        self.exact
            .retain(|name| Some(name.as_str()) != old && name.to_lowercase() != folded);
        self.replace.insert(key.to_string(), value.to_string());
        self.exact.push(key.to_string());
        Ok(())
    }
    pub fn add_hint(&mut self, word: &str) {
        let key = word.to_lowercase();
        self.terms.retain(|t| t.to_lowercase() != key);
        if !crate::vocabulary::custom(word) && !self.personal(word) {
            self.priority.push(word.to_string());
        }
        self.terms.insert(0, word.to_string());
    }
    /// Accept both of the v1 editors' arrows as well as a plain equals sign.
    /// Reject malformed rules before saving so an edit cannot erase the old set.
    pub fn parse(hints: &str, changes: &str) -> Result<Self> {
        let mut d = Self {
            terms: hints
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
            ..Self::default()
        };
        for (index, line) in changes.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Some((from, to)) = line
                .split_once("=>")
                .or_else(|| line.split_once("->"))
                .or_else(|| line.split_once('='))
            else {
                anyhow::bail!("Replacement {} needs a separator.", index + 1)
            };
            let exact = from.starts_with('!');
            let key = from.strip_prefix('!').unwrap_or(from).trim();
            let to = to.trim();
            ensure!(
                !key.is_empty() && !to.is_empty(),
                "Fill in both sides of replacement {}.",
                index + 1
            );
            let folded = key.to_lowercase();
            d.replace.retain(|name, _| name.to_lowercase() != folded);
            d.exact.retain(|name| name.to_lowercase() != folded);
            if exact {
                d.exact.push(key.into())
            }
            d.replace.insert(key.into(), to.into());
        }
        Ok(d)
    }
}
pub static CODING: LazyLock<Dictionary> = LazyLock::new(|| {
    serde_json::from_str(include_str!("coding.json")).expect("built-in vocabulary")
});

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub model: Model,
    pub backup: Option<Model>,
    pub backend: Backend,
    pub language: String,
    pub microphone: String,
    pub models_dir: String,
    pub shortcut: String,
    pub hold: bool,
    pub paste: bool,
    pub clipboard: bool,
    pub restore: bool,
    pub paste_last: bool,
    pub near_cursor: bool,
    pub duck: bool,
    pub volume: u8,
    pub unload: bool,
    pub early: bool,
    pub cloud_early: bool,
    pub dictionary: Dictionary,
    pub vocabulary: bool,
    pub learn: bool,
    // Derived only from the encrypted history. Never serialize these as
    // normal settings, export them to a cloud phrase list or persist twice.
    #[serde(skip)]
    pub learned: Vec<String>,
    /// DPAPI envelope only. Never include a readable block list in JSON.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub muted_spellings: String,
    #[serde(skip)]
    pub ignored: Vec<String>,
    pub cloud_key: String,
    pub prompting: bool,
    pub prompt_model: String,
    pub planning: Planning,
    pub fidelity: Check,
    pub start_minimized: bool,
    pub beam: bool,
    pub onboarding: bool,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Check {
    Off,
    Record,
    Review,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Planning {
    Off,
    Hints,
    Full,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            model: Model::Turbo,
            backup: None,
            backend: Backend::Auto,
            language: "auto".into(),
            microphone: String::new(),
            models_dir: String::new(),
            shortcut: "Alt+Q".into(),
            hold: false,
            paste: true,
            clipboard: true,
            restore: false,
            paste_last: false,
            near_cursor: false,
            duck: false,
            volume: 30,
            unload: true,
            early: true,
            cloud_early: false,
            dictionary: CODING.clone(),
            vocabulary: true,
            learn: true,
            learned: Vec::new(),
            muted_spellings: String::new(),
            ignored: Vec::new(),
            cloud_key: String::new(),
            prompting: false,
            prompt_model: "google/gemini-3.1-flash-lite".into(),
            planning: Planning::Off,
            fidelity: Check::Off,
            start_minimized: false,
            beam: false,
            onboarding: true,
        }
    }
}
impl Settings {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.model.supports(&self.language),
            "This model does not offer that language. Choose Auto or a supported language."
        );
        ensure!(self.volume <= 100, "Volume must be between 0 and 100");
        if let Some(m) = self.backup {
            ensure!(
                m.cloud() && m != self.model && (!self.model.cloud() || m.supports(&self.language)),
                "Choose a different cloud backup supporting this language, or turn backup off"
            )
        }
        ensure!(
            !self.paste || self.clipboard,
            "Auto-paste requires clipboard access"
        );
        ensure!(
            !self.prompting || !self.prompt_model.trim().is_empty(),
            "Select a prompting model"
        );
        Ok(())
    }
    pub fn select(&mut self, model: Model) {
        self.model = model;
        if !model.supports(&self.language) {
            self.language = if model.supports("auto") { "auto" } else { "en" }.into()
        }
        if self
            .backup
            .is_some_and(|b| b == model || !b.supports(&self.language))
        {
            self.backup = None
        }
    }
    pub fn hints(&self) -> Vec<String> {
        if !self.vocabulary {
            return vec![];
        }
        let mut seen = std::collections::HashSet::new();
        let mut terms: Vec<_> = self
            .dictionary
            .terms
            .iter()
            .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|t| {
                !t.is_empty() && !t.chars().any(char::is_control) && seen.insert(t.to_lowercase())
            })
            .collect();
        terms.sort_by_key(|s| {
            if self.dictionary.personal(s) {
                0
            } else if ["Claude", "Anthropic", "kubectl", "PostgreSQL", "TypeScript"]
                .contains(&s.as_str())
            {
                1
            } else {
                2
            }
        });
        terms.truncate(50);
        terms
    }
    /// Recompute for the actual route, including an explicit cloud backup.
    /// Only the configured dictionary may leave this machine as a hint list.
    pub fn cloud_terms(&self, model: Model) -> Vec<String> {
        match model {
            Model::Mai | Model::Mai25 => self.hints(),
            Model::Gpt | Model::GptMini | Model::CloudTurbo | Model::CloudLarge => {
                // Avoid a long English bias for multilingual audio. Some hosted
                // Whisper routes ignore prompts, so shared rules still run locally.
                let mut bytes = 0;
                self.hints()
                    .into_iter()
                    .filter(|term| {
                        if !self.dictionary.personal(term) && self.language != "en" {
                            return false;
                        }
                        let size = term.chars().count() + 2;
                        if size > 98 || bytes + size > 200 {
                            return false;
                        }
                        bytes += size;
                        true
                    })
                    .collect()
            }
            // No implicit keyterm surcharge on Scribe, no unsupported options
            // on other services. Both still get the local correction pass.
            _ => Vec::new(),
        }
    }
    pub fn local_terms(&self) -> Vec<String> {
        if !self.vocabulary {
            return Vec::new();
        }
        // Keep the generic English catalog out of auto-detection and other
        // languages. A small personalized list is enough to bias spelling
        // without inserting an English instruction or another decode pass.
        let mut terms = self.hints();
        if self.language != "en" {
            terms.retain(|t| self.dictionary.personal(t));
        }
        let mut seen = std::collections::HashSet::new();
        let mut result = Vec::new();
        let mut used = 0;
        let limit = if self.language == "en" { 200 } else { 116 };
        // A learned spelling can fix case after recognition. It must never
        // seed a decoder with a name from another take.
        for term in &terms {
            let count = term.chars().count();
            if count > 96 || !seen.insert(term.to_lowercase()) {
                continue;
            }
            let extra = count + if used == 0 { 0 } else { 2 };
            if used + extra <= limit && result.len() < 50 {
                result.push(term.clone());
                used += extra
            }
        }
        result
    }
    pub fn prompt(&self) -> String {
        if self.model.info().kind != Engine::Whisper {
            return String::new();
        }
        self.local_terms().join(", ")
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn auto_uses_personal_terms_without_exporting_learned_names() {
        let mut s = Settings::default();
        s.dictionary.terms.insert(0, "Čakovec".into());
        s.learned.push("AcmeCloud".into());
        assert_eq!(s.prompt(), "Čakovec");
        assert!(!s.prompt().contains("AcmeCloud"));
        for &model in Model::ALL {
            assert!(!s.cloud_terms(model).contains(&"AcmeCloud".to_owned()));
        }
        assert_eq!(s.hints()[0], "Čakovec");
        assert!(!s.hints().contains(&"AcmeCloud".into()));
        assert!(!serde_json::to_string(&s).unwrap().contains("AcmeCloud"));
        s.learn = false;
        assert_eq!(s.prompt(), "Čakovec");
        s.language = "hr".into();
        assert_eq!(s.prompt(), "Čakovec");
        s.vocabulary = false;
        assert!(s.prompt().is_empty() && s.hints().is_empty());
    }
    #[test]
    fn chosen_builtin_reaches_both_budgets_without_duplication() {
        let mut s = Settings::default();
        let size = s.dictionary.terms.len();
        s.dictionary.add_hint("GitHub");
        s.dictionary.add_hint("GitHub");
        assert_eq!(s.dictionary.terms.len(), size);
        assert_eq!(s.prompt(), "GitHub");
        assert_eq!(s.hints()[0], "GitHub");
        assert_eq!(s.dictionary.priority.len(), 1);
    }
    #[test]
    fn exact_rules_are_not_exported_as_hints() {
        let mut s = Settings::default();
        for bad in ["!keyword", "a->b", "a=b", "", "one\ntwo"] {
            assert!(s.dictionary.set_rule(bad, "CustomName", None).is_err());
        }
        s.dictionary
            .set_rule("ŠI benik", "CustomName", None)
            .unwrap();
        s.dictionary
            .set_rule("ši benik", "PrivateBrand", None)
            .unwrap();
        assert_eq!(
            s.dictionary.replace.get("ši benik").unwrap(),
            "PrivateBrand"
        );
        assert!(!s.dictionary.replace.contains_key("ŠI benik"));
        assert!(!s.hints().contains(&"PrivateBrand".into()));
        assert!(!s.prompt().contains("PrivateBrand"));
    }
    #[test]
    fn all_models() {
        let mut s = Settings::default();
        for &m in Model::ALL {
            s.select(m);
            s.validate().unwrap();
            assert_eq!(m.cloud(), m.download().is_none())
        }
        assert_eq!(Model::from_legacy(16), Some(Model::Mai));
        assert!(Model::from_legacy(15).is_none())
    }
    #[test]
    fn hints() {
        let mut s = Settings::default();
        assert_eq!(s.prompt(), "");
        s.language = "en".into();
        s.dictionary.terms.push("Čakovec".into());
        assert!(s.prompt().starts_with("Čakovec"));
        assert!(s.prompt().len() <= 200);
        assert_eq!(s.hints().len(), 50);
        s.dictionary = Dictionary::default();
        assert!(s.hints().is_empty())
    }
}
