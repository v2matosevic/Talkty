namespace Talkty.App.Models;

/// <summary>
/// Available speech recognition model profiles.
/// Each profile represents a different size/speed/accuracy tradeoff.
/// </summary>
public enum ModelProfile
{
    // Whisper English-only models (fast, English optimized)
    Tiny,           // tiny.en - Fastest, lowest accuracy
    Base,           // base.en - Fast, better accuracy
    Small,          // small.en - Balanced
    Medium,         // medium.en - Good accuracy, slower

    // Whisper Multilingual models
    Large,          // large-v3 - Best accuracy, slowest, 99+ languages
    LargeTurbo,     // large-v3-turbo - 6x faster than Large, 99+ languages (RECOMMENDED)

    // Distil-Whisper (English-optimized, fastest Whisper variant)
    DistilLargeV3,  // distil-large-v3 - Fastest English, near Large accuracy

    // SenseVoice (Alibaba) - 50+ languages, 15x faster than Whisper-Large
    SenseVoice,

    // Quantized models — smaller download, faster inference, ~same accuracy
    SmallQ5,        // small.en quantized - 190 MB vs 466 MB, ideal for CPU
    LargeTurboQ5,   // large-v3-turbo quantized - 574 MB vs 1.6 GB, ideal for CPU multilingual
    MediumQ5,       // medium.en quantized - 539 MB vs 1.5 GB, ideal for CPU

    // Cloud (OpenRouter API) — opt-in, NOT offline, per-use cost. Local Whisper stays the default.
    CloudGpt4oTranscribe,       // openai/gpt-4o-transcribe — top accuracy, robust to jargon
    CloudGpt4oMiniTranscribe,   // openai/gpt-4o-mini-transcribe — fast & cheap
    CloudWhisperLargeV3,        // openai/whisper-large-v3 — multilingual, accurate
    CloudWhisperLargeV3Turbo,   // openai/whisper-large-v3-turbo — multilingual, faster
    CloudQwen3Asr,              // qwen/qwen3-asr-flash-2026-02-10 — low cost, robust in noise
    CloudMaiTranscribe2,        // microsoft/mai-transcribe-2 — $0.10/h, 60 languages
    CloudQwen3Asr17B            // Append only: existing settings store numeric enum values.
}

/// <summary>
/// The transcription engine type for a model.
/// </summary>
public enum TranscriptionEngine
{
    Whisper,        // Whisper.net (whisper.cpp)
    SherpaOnnx,     // sherpa-onnx (SenseVoice, Moonshine)
    OpenRouter      // OpenRouter cloud API (GPT-4o Transcribe, Whisper, Qwen, ...)
}

public static class ModelProfileExtensions
{
    /// <summary>
    /// Gets the transcription engine required for this model profile.
    /// </summary>
    public static TranscriptionEngine GetEngine(this ModelProfile profile) => profile switch
    {
        ModelProfile.SenseVoice => TranscriptionEngine.SherpaOnnx,
        ModelProfile.CloudGpt4oTranscribe
            or ModelProfile.CloudGpt4oMiniTranscribe
            or ModelProfile.CloudWhisperLargeV3
            or ModelProfile.CloudWhisperLargeV3Turbo
            or ModelProfile.CloudQwen3Asr
            or ModelProfile.CloudQwen3Asr17B
            or ModelProfile.CloudMaiTranscribe2 => TranscriptionEngine.OpenRouter,
        _ => TranscriptionEngine.Whisper
    };

    /// <summary>
    /// Whether this profile runs against the cloud (OpenRouter) rather than a local model.
    /// Cloud profiles skip the download / GPU / on-disk-file machinery.
    /// </summary>
    public static bool IsCloud(this ModelProfile profile) =>
        profile.GetEngine() == TranscriptionEngine.OpenRouter;

    /// <summary>
    /// The OpenRouter model slug for a cloud profile (empty for local profiles).
    /// </summary>
    public static string GetOpenRouterModelId(this ModelProfile profile) => profile switch
    {
        ModelProfile.CloudGpt4oTranscribe => "openai/gpt-4o-transcribe",
        ModelProfile.CloudGpt4oMiniTranscribe => "openai/gpt-4o-mini-transcribe",
        ModelProfile.CloudWhisperLargeV3 => "openai/whisper-large-v3",
        ModelProfile.CloudWhisperLargeV3Turbo => "openai/whisper-large-v3-turbo",
        ModelProfile.CloudQwen3Asr => "qwen/qwen3-asr-flash-2026-02-10",
        ModelProfile.CloudMaiTranscribe2 => "microsoft/mai-transcribe-2",
        ModelProfile.CloudQwen3Asr17B => "qwen/qwen3-asr-1.7b",
        _ => ""
    };

    /// <summary>
    /// Gets the model file name for download and storage.
    /// </summary>
    public static string GetModelFileName(this ModelProfile profile) => profile switch
    {
        ModelProfile.Tiny => "ggml-tiny.en.bin",
        ModelProfile.Base => "ggml-base.en.bin",
        ModelProfile.Small => "ggml-small.en.bin",
        ModelProfile.Medium => "ggml-medium.en.bin",
        ModelProfile.Large => "ggml-large-v3.bin",
        ModelProfile.LargeTurbo => "ggml-large-v3-turbo.bin",
        ModelProfile.DistilLargeV3 => "ggml-distil-large-v3.bin",
        ModelProfile.SenseVoice => "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17",
        ModelProfile.SmallQ5 => "ggml-small.en-q5_1.bin",
        ModelProfile.LargeTurboQ5 => "ggml-large-v3-turbo-q5_0.bin",
        ModelProfile.MediumQ5 => "ggml-medium.en-q5_0.bin",
        _ => "ggml-tiny.en.bin"
    };

    /// <summary>
    /// Gets a user-friendly display name with size and key characteristics.
    /// </summary>
    public static string GetDisplayName(this ModelProfile profile) => profile switch
    {
        ModelProfile.Tiny => "Tiny (75 MB) - Fastest",
        ModelProfile.Base => "Base (142 MB) - Fast",
        ModelProfile.Small => "Small (466 MB) - Balanced",
        ModelProfile.Medium => "Medium (1.5 GB) - Accurate",
        ModelProfile.Large => "Large v3 (3.1 GB) - Best, Multilingual",
        ModelProfile.LargeTurbo => "Large v3 Turbo (1.6 GB) - Fast & Multilingual",
        ModelProfile.DistilLargeV3 => "Distil Large v3 (756 MB) - Fastest English",
        ModelProfile.SenseVoice => "SenseVoice (1 GB) - Ultra Fast",
        ModelProfile.SmallQ5 => "Small Lite (190 MB) - Fast English, Low RAM",
        ModelProfile.LargeTurboQ5 => "Large Turbo Lite (574 MB) - Fast Multilingual, Low RAM",
        ModelProfile.MediumQ5 => "Medium Lite (539 MB) - Accurate English, Low RAM",
        ModelProfile.CloudGpt4oTranscribe => "GPT-4o Transcribe (Cloud) - Top Accuracy",
        ModelProfile.CloudGpt4oMiniTranscribe => "GPT-4o Mini Transcribe (Cloud) - Fast & Cheap",
        ModelProfile.CloudWhisperLargeV3 => "Whisper Large V3 (Cloud) - Multilingual",
        ModelProfile.CloudWhisperLargeV3Turbo => "Whisper Large V3 Turbo (Cloud) - Fast Multilingual",
        ModelProfile.CloudQwen3Asr => "Qwen3 ASR Flash (Cloud) - Low Cost",
        ModelProfile.CloudMaiTranscribe2 => "MAI-Transcribe 2 (Cloud) - Fast, 60 Languages",
        ModelProfile.CloudQwen3Asr17B => "Qwen3 ASR 1.7B (Cloud) - Budget Backup",
        _ => "Unknown"
    };

    /// <summary>
    /// Gets a short description of the model's key characteristics.
    /// </summary>
    public static string GetDescription(this ModelProfile profile) => profile switch
    {
        ModelProfile.Tiny => "English only. Best for quick notes.",
        ModelProfile.Base => "English only. Good balance of speed and accuracy.",
        ModelProfile.Small => "English only. Reliable everyday use.",
        ModelProfile.Medium => "English only. High accuracy, slower processing.",
        ModelProfile.Large => "99+ languages. Highest accuracy, slowest.",
        ModelProfile.LargeTurbo => "99+ languages. 6x faster than Large, recommended for multilingual.",
        ModelProfile.DistilLargeV3 => "English only. Near-Large accuracy at 6x speed.",
        ModelProfile.SenseVoice => "50+ languages. 15x faster than Whisper-Large. Alibaba model.",
        ModelProfile.SmallQ5 => "English only. Quantized for speed — ideal for CPU-only systems.",
        ModelProfile.LargeTurboQ5 => "99+ languages. Quantized — best for CPU/iGPU systems.",
        ModelProfile.MediumQ5 => "English only. Quantized for speed — good accuracy on slower hardware.",
        ModelProfile.CloudGpt4oTranscribe => "Cloud API. Highest accuracy, robust to accents & technical jargon. Needs OpenRouter key.",
        ModelProfile.CloudGpt4oMiniTranscribe => "Cloud API. Fast and inexpensive, strong everyday quality. Needs OpenRouter key.",
        ModelProfile.CloudWhisperLargeV3 => "Cloud API. 99+ languages, high accuracy, no local compute. Needs OpenRouter key.",
        ModelProfile.CloudWhisperLargeV3Turbo => "Cloud API. 99+ languages, faster variant. Needs OpenRouter key.",
        ModelProfile.CloudQwen3Asr => "Cloud API. Low cost, robust in noise. Needs OpenRouter key.",
        ModelProfile.CloudMaiTranscribe2 => "Cloud API. Fast, 60 languages (not Croatian or Serbian), filler words removed. Needs OpenRouter key.",
        ModelProfile.CloudQwen3Asr17B => "Cloud API. About $0.029/hour, 30 languages (not Croatian or Serbian). Needs OpenRouter key.",
        _ => ""
    };

    /// <summary>
    /// Gets the download URL for the model.
    /// </summary>
    public static string GetDownloadUrl(this ModelProfile profile) => profile switch
    {
        // Whisper models from HuggingFace (ggerganov/whisper.cpp)
        ModelProfile.Tiny => "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.en.bin",
        ModelProfile.Base => "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en.bin",
        ModelProfile.Small => "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en.bin",
        ModelProfile.Medium => "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium.en.bin",
        ModelProfile.Large => "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3.bin",
        ModelProfile.LargeTurbo => "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin",
        ModelProfile.DistilLargeV3 => "https://huggingface.co/distil-whisper/distil-large-v3-ggml/resolve/main/ggml-distil-large-v3.bin",
        // SherpaOnnx models - these are directories, handled differently
        ModelProfile.SenseVoice => "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17.tar.bz2",
        // Quantized models from HuggingFace
        ModelProfile.SmallQ5 => "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q5_1.bin",
        ModelProfile.LargeTurboQ5 => "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
        ModelProfile.MediumQ5 => "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium.en-q5_0.bin",
        _ => ""
    };

    /// <summary>
    /// Gets the expected model file size in bytes (approximate).
    /// </summary>
    public static long GetModelSize(this ModelProfile profile) => profile switch
    {
        ModelProfile.Tiny => 75_000_000,        // ~75 MB
        ModelProfile.Base => 142_000_000,       // ~142 MB
        ModelProfile.Small => 466_000_000,      // ~466 MB
        ModelProfile.Medium => 1_530_000_000,   // ~1.5 GB
        ModelProfile.Large => 3_100_000_000,    // ~3.1 GB
        ModelProfile.LargeTurbo => 1_620_000_000, // ~1.6 GB
        ModelProfile.DistilLargeV3 => 756_000_000, // ~756 MB
        ModelProfile.SenseVoice => 1_050_000_000, // ~1 GB (compressed archive)
        ModelProfile.SmallQ5 => 190_000_000,    // ~190 MB
        ModelProfile.LargeTurboQ5 => 574_000_000, // ~574 MB
        ModelProfile.MediumQ5 => 539_000_000,   // ~539 MB
        _ => 0
    };

    /// <summary>
    /// Gets the model size as a display string.
    /// </summary>
    public static string GetSizeDisplay(this ModelProfile profile) => profile switch
    {
        ModelProfile.Tiny => "75 MB",
        ModelProfile.Base => "142 MB",
        ModelProfile.Small => "466 MB",
        ModelProfile.Medium => "1.5 GB",
        ModelProfile.Large => "3.1 GB",
        ModelProfile.LargeTurbo => "1.6 GB",
        ModelProfile.DistilLargeV3 => "756 MB",
        ModelProfile.SenseVoice => "1 GB",
        ModelProfile.SmallQ5 => "190 MB",
        ModelProfile.LargeTurboQ5 => "574 MB",
        ModelProfile.MediumQ5 => "539 MB",
        ModelProfile.CloudGpt4oTranscribe
            or ModelProfile.CloudGpt4oMiniTranscribe
            or ModelProfile.CloudWhisperLargeV3
            or ModelProfile.CloudWhisperLargeV3Turbo
            or ModelProfile.CloudQwen3Asr
            or ModelProfile.CloudMaiTranscribe2 => "Cloud",
        _ => "Unknown"
    };

    /// <summary>
    /// Gets supported languages for the model.
    /// </summary>
    public static string[] GetSupportedLanguages(this ModelProfile profile) => profile switch
    {
        ModelProfile.Large => GetWhisperMultilingualLanguages(),
        ModelProfile.LargeTurbo => GetWhisperMultilingualLanguages(),
        ModelProfile.LargeTurboQ5 => GetWhisperMultilingualLanguages(),
        ModelProfile.SenseVoice => ["zh", "en", "ja", "ko", "yue", "auto"],
        ModelProfile.CloudMaiTranscribe2 => GetMaiTranscribe2Languages(),
        ModelProfile.CloudQwen3Asr17B => ["zh", "en", "yue", "ar", "de", "fr", "es", "pt", "id", "it", "ko", "ru", "th", "vi", "ja", "tr", "hi", "ms", "nl", "sv", "da", "fi", "pl", "cs", "fil", "fa", "el", "hu", "mk", "ro", "auto"],
        ModelProfile.CloudQwen3Asr => ["zh", "en", "ar", "fr", "de", "es", "it", "pt", "ru", "ja", "ko", "auto"],
        // Cloud transcription models are all multilingual.
        ModelProfile.CloudGpt4oTranscribe
            or ModelProfile.CloudGpt4oMiniTranscribe
            or ModelProfile.CloudWhisperLargeV3
            or ModelProfile.CloudWhisperLargeV3Turbo => GetWhisperMultilingualLanguages(),
        _ => ["en"]
    };

    /// <summary>
    /// Checks if this model supports a specific language.
    /// </summary>
    public static bool SupportsLanguage(this ModelProfile profile, string languageCode)
    {
        var supported = profile.GetSupportedLanguages();
        return supported.Contains(languageCode, StringComparer.OrdinalIgnoreCase);
    }

    /// <summary>
    /// Checks if this model supports automatic language detection.
    /// </summary>
    public static bool SupportsAutoDetect(this ModelProfile profile) => profile switch
    {
        ModelProfile.CloudQwen3Asr17B => true,
        ModelProfile.Large => true,
        ModelProfile.LargeTurbo => true,
        ModelProfile.LargeTurboQ5 => true,
        ModelProfile.SenseVoice => true,
        ModelProfile.CloudGpt4oTranscribe
            or ModelProfile.CloudGpt4oMiniTranscribe
            or ModelProfile.CloudWhisperLargeV3
            or ModelProfile.CloudWhisperLargeV3Turbo
            or ModelProfile.CloudQwen3Asr
            or ModelProfile.CloudMaiTranscribe2 => true,
        _ => false
    };

    /// <summary>
    /// Gets the relative speed rating (1-5, higher is faster).
    /// </summary>
    public static int GetSpeedRating(this ModelProfile profile) => profile switch
    {
        ModelProfile.Tiny => 5,
        ModelProfile.Base => 4,
        ModelProfile.Small => 3,
        ModelProfile.Medium => 2,
        ModelProfile.Large => 1,
        ModelProfile.LargeTurbo => 4,
        ModelProfile.DistilLargeV3 => 5,
        ModelProfile.SenseVoice => 5,
        ModelProfile.SmallQ5 => 4,
        ModelProfile.LargeTurboQ5 => 5,
        ModelProfile.MediumQ5 => 3,
        // Cloud: no local compute, but bounded by network round-trip.
        ModelProfile.CloudGpt4oTranscribe
            or ModelProfile.CloudGpt4oMiniTranscribe
            or ModelProfile.CloudWhisperLargeV3
            or ModelProfile.CloudWhisperLargeV3Turbo
            or ModelProfile.CloudQwen3Asr
            or ModelProfile.CloudMaiTranscribe2 => 4,
        _ => 3
    };

    /// <summary>
    /// Gets the relative accuracy rating (1-5, higher is more accurate).
    /// </summary>
    public static int GetAccuracyRating(this ModelProfile profile) => profile switch
    {
        ModelProfile.Tiny => 2,
        ModelProfile.Base => 3,
        ModelProfile.Small => 3,
        ModelProfile.Medium => 4,
        ModelProfile.Large => 5,
        ModelProfile.LargeTurbo => 4,
        ModelProfile.DistilLargeV3 => 4,
        ModelProfile.SenseVoice => 4,
        ModelProfile.SmallQ5 => 3,
        ModelProfile.LargeTurboQ5 => 4,
        ModelProfile.MediumQ5 => 4,
        ModelProfile.CloudGpt4oTranscribe => 5,
        ModelProfile.CloudWhisperLargeV3 => 5,
        ModelProfile.CloudGpt4oMiniTranscribe => 4,
        ModelProfile.CloudWhisperLargeV3Turbo => 4,
        ModelProfile.CloudQwen3Asr => 4,
        ModelProfile.CloudMaiTranscribe2 => 5,     // Microsoft reports #1 on FLEURS (vendor claim)
        _ => 3
    };

    /// <summary>
    /// Checks if this is a recommended/featured model.
    /// </summary>
    public static bool IsRecommended(this ModelProfile profile) => profile switch
    {
        ModelProfile.LargeTurbo => true,           // Best multilingual balance (GPU)
        ModelProfile.DistilLargeV3 => true,        // Best English (GPU)
        ModelProfile.LargeTurboQ5 => true,         // Best multilingual balance (CPU)
        ModelProfile.SmallQ5 => true,              // Best for low-power CPU systems
        ModelProfile.CloudMaiTranscribe2 => true,  // Main cloud model: cheapest, fast, clean output
        _ => false
    };

    // Whisper multilingual language codes (99+ languages)
    private static string[] GetWhisperMultilingualLanguages() =>
    [
        "en", "zh", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl", "ca",
        "nl", "ar", "sv", "it", "id", "hi", "fi", "vi", "he", "uk", "el", "ms",
        "cs", "ro", "da", "hu", "ta", "no", "th", "ur", "hr", "bg", "lt", "la",
        "mi", "ml", "cy", "sk", "te", "fa", "lv", "bn", "sr", "az", "sl", "kn",
        "et", "mk", "br", "eu", "is", "hy", "ne", "mn", "bs", "kk", "sq", "sw",
        "gl", "mr", "pa", "si", "km", "sn", "yo", "so", "af", "oc", "ka", "be",
        "tg", "sd", "gu", "am", "yi", "lo", "uz", "fo", "ht", "ps", "tk", "nn",
        "mt", "sa", "lb", "my", "bo", "tl", "mg", "as", "tt", "haw", "ln", "ha",
        "ba", "jw", "su", "auto"
    ];

    // MAI-Transcribe-2's 60 languages, per Microsoft's Azure Speech docs (2026-09-10). Its own codes:
    // Norwegian is "nb" and Filipino "fil", not Whisper's "no"/"tl". No Croatian or Serbian.
    private static string[] GetMaiTranscribe2Languages() =>
    [
        "af", "ar", "as", "az", "bg", "bn", "bs", "ca", "cs", "da", "de", "el",
        "en", "es", "et", "fa", "fi", "fil", "fr", "gl", "gu", "he", "hi", "hu",
        "hy", "id", "is", "it", "ja", "kk", "kn", "ko", "lt", "lv", "mk", "ml",
        "mr", "ms", "nb", "ne", "nl", "or", "pa", "pl", "pt", "ro", "ru", "sk",
        "sl", "sv", "sw", "ta", "te", "th", "tr", "uk", "ur", "vi", "yue", "zh",
        "auto"
    ];
}
