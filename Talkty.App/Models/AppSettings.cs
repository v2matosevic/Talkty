using System.Windows.Input;
using Talkty.App;

namespace Talkty.App.Models;

public class AppSettings
{
    public ModelProfile ModelProfile { get; set; } = ModelProfile.Tiny;
    public ModelProfile? CloudFallbackModel { get; set; } = Models.ModelProfile.CloudQwen3Asr;
    public string? SelectedMicrophoneId { get; set; }
    public bool CopyToClipboard { get; set; } = true;
    public bool AutoPaste { get; set; } = false;

    /// <summary>Recognize whole takes during pauses; reuse only identical final audio.</summary>
    public bool TranscribeDuringPauses { get; set; } = true;

    /// <summary>
    /// After a successful auto-paste, put whatever was on the clipboard before the
    /// recording back on it — dictation stops eating what the user had copied.
    /// Off by default: many users deliberately re-paste the transcription afterwards.
    /// Only text content is preserved (images/files are skipped).
    /// </summary>
    public bool RestoreClipboardAfterPaste { get; set; } = false;

    /// <summary>
    /// Opt-in: position the recording pill near the text caret of the focused app (falling
    /// back to the mouse cursor, then bottom-center of the active monitor). Default is OFF —
    /// the pill sits at the bottom-center of the monitor the cursor is on, which stays out
    /// of the way of what the user is typing.
    /// </summary>
    public bool OverlayNearTextCursor { get; set; } = false;
    public string Language { get; set; } = "en";
    public bool AutoDetectLanguage { get; set; } = false;
    public string ModelsPath { get; set; } = string.Empty;

    /// <summary>
    /// Whether to use GPU acceleration for transcription.
    /// When true, prefers CUDA or Vulkan. When false, uses CPU.
    /// </summary>
    public bool UseGpu { get; set; } = false;

    /// <summary>
    /// Whether to lower system volume during recording to prevent audio interference.
    /// </summary>
    public bool DuckVolumeWhileRecording { get; set; } = false;

    /// <summary>
    /// The level to duck volume to during recording (0.05 to 1.0).
    /// Lower values = quieter. Default is 0.20 (20% of original).
    /// </summary>
    public float VolumeDuckLevel { get; set; } = 0.20f;

    /// <summary>
    /// Unload the local speech model after ~15 minutes without a transcription to free
    /// RAM/VRAM while the app idles in the tray. It reloads transparently on the next
    /// recording (the reload overlaps with speaking, so it's rarely felt).
    /// </summary>
    public bool UnloadModelWhenIdle { get; set; } = true;

    /// <summary>
    /// Whether to use the custom vocabulary prompt during transcription.
    /// </summary>
    public bool UseCustomVocabulary { get; set; } = true;

    /// <summary>
    /// Custom vocabulary terms passed to Whisper's initial_prompt to bias
    /// transcription toward correct spelling of technical jargon.
    /// </summary>
    public List<string>? CustomVocabulary { get; set; }

    /// <summary>
    /// Post-transcription text replacements for words Whisper consistently misrecognizes.
    /// Key = misheard text (case-insensitive), Value = correct replacement.
    /// Applied deterministically after transcription for 100% reliability.
    /// </summary>
    public List<string> ExactSpellingKeys { get; set; } = [];
    public Dictionary<string, string>? TextReplacements { get; set; }

    /// <summary>
    /// OpenRouter API key for cloud transcription, stored ENCRYPTED (Windows DPAPI, CurrentUser).
    /// Never holds plaintext on disk. Encrypt via <c>ApiKeyProtector.Protect</c> before assigning;
    /// decrypt via <c>ApiKeyProtector.Unprotect</c> at point of use.
    /// </summary>
    public string? OpenRouterApiKeyEncrypted { get; set; }

    /// <summary>
    /// OpenRouter model slug the "Prompting" feature uses to expand dictation into a coding-agent
    /// prompt. User-selectable in Settings; defaults to the fastest, lowest-latency option (the
    /// completeness guard auto-escalates to a stronger model if it ever summarizes, so speed is the
    /// right default). The refiner keeps the remaining built-in models as automatic fallbacks
    /// regardless of this choice.
    /// </summary>
    public string PromptingModel { get; set; } = "google/gemini-3.1-flash-lite";

    /// <summary>Opt-in rewrite of ordinary dictation into an agent prompt. Adds a paid text request.</summary>
    public bool PromptingEnabled { get; set; } = false;

    /// <summary>
    /// Optional fidelity check on a generated prompt: does it still carry every instruction, value
    /// and prohibition from the dictation? Runs only when Prompting produced a prompt, using the
    /// OpenRouter key above. Record only (the default) changes nothing the user sees and keeps a
    /// local comparison record; Review additionally shows a concern after the prompt is delivered.
    /// Persisted BY NUMBER — never reorder <see cref="PromptFidelityMode"/>.
    /// </summary>
    public PromptFidelityMode PromptFidelity { get; set; } = PromptFidelityMode.RecordOnly;

    /// <summary>
    /// Whether a fast decision runs BEFORE refinement to classify the dictation, and how much it
    /// may change. Off by default because Full changes what gets delivered. Persisted BY NUMBER —
    /// never reorder <see cref="Models.PromptPlanning"/>.
    /// </summary>
    public PromptPlanning PromptPlanning { get; set; } = PromptPlanning.Off;

    public bool HoldToTalkEnabled { get; set; }

    // Hotkey settings
    public HotkeyModifiers HotkeyModifier { get; set; } = HotkeyModifiers.Alt;
    public Key HotkeyKey { get; set; } = Key.Q;

    // ─── Command mode ───────────────────────────────────────────────────
    // A second hotkey that records exactly like the first, but hands the
    // transcript to a local daemon instead of the clipboard. Off by default:
    // it does nothing at all until an endpoint and token are configured.

    /// <summary>Whether the command hotkey is registered at all.</summary>
    public bool CommandMode { get; set; } = false;

    /// <summary>Second hotkey. Alt+W sits next to Alt+Q on purpose.</summary>
    public HotkeyModifiers CommandHotkeyModifier { get; set; } = HotkeyModifiers.Alt;
    public Key CommandHotkeyKey { get; set; } = Key.W;

    /// <summary>Local daemon endpoint. A non-loopback address is refused, not dialled.</summary>
    public string CommandEndpoint { get; set; } = Constants.VoiceCommandDefaultEndpoint;

    /// <summary>Shared token the daemon expects. From `hermes voice token`.</summary>
    public string CommandToken { get; set; } = "";

    // UX hint tracking - tracks which hints the user has seen
    public UserHints Hints { get; set; } = new();
}

public class UserHints
{
    public bool HasSeenTrayMinimizeHint { get; set; }
    public int AppLaunchCount { get; set; }
}

[Flags]
public enum HotkeyModifiers : uint
{
    None = 0,
    Alt = 0x0001,
    Ctrl = 0x0002,
    Shift = 0x0004,
    Win = 0x0008
}
