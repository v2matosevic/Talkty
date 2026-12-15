# Talkty

[![Windows build and portable core](https://github.com/v2matosevic/Talkty/actions/workflows/talkty2.yml/badge.svg)](https://github.com/v2matosevic/Talkty/actions/workflows/talkty2.yml)
[![Latest release](https://img.shields.io/github/v/release/v2matosevic/Talkty)](https://github.com/v2matosevic/Talkty/releases/latest)
[![MIT](https://img.shields.io/badge/license-MIT-6c66b4.svg)](LICENSE)

Press **Alt+Q**, speak, then press **Alt+Q** again. Talkty transcribes your voice and pastes the result at the cursor. Local dictation runs offline after a one-time model download. You can also use a cloud model with your own OpenRouter key.

**[Download 2.0.0 for Windows x64](https://github.com/v2matosevic/Talkty/releases/download/v2.0.0/TalktySetup-2.0.0.exe)** · [SHA-256](https://github.com/v2matosevic/Talkty/releases/download/v2.0.0/TalktySetup-2.0.0.sha256) · [Quick start](docs/TALKTY-2.md) · [Build from source](talkty2/README.md) · [macOS project](https://github.com/v2matosevic/talkty-mac)

<p>
  <img src="docs/windows/history.png" width="46%" alt="Searchable history with starred transcripts and copy actions">
  <img src="docs/windows/models.png" width="46%" alt="Windows model picker with local and cloud options">
</p>

## Get started

1. On Windows 10 or 11 x64, run the installer from [Releases](https://github.com/v2matosevic/Talkty/releases). Choose startup at sign-in if you want Talkty in the tray.
2. Open **Models → On this PC** and download **Turbo Q5** for a compact first model, or **Large v3 Turbo** for the full Turbo model. Setup verifies downloads before use.
3. Put your cursor in an editor. Press **Alt+Q** to start and stop. **Escape** cancels a take before delivery. The recording pill follows the focused display.

Close the window to keep dictation available in the tray. Launch **Talkty** from Start to bring it back. Use **Settings → Quit** to exit.

> **Moving from 1.x?** Turn off the old startup option and quit it first. You can install Talkty 2 side by side. [Back up the full old profile](docs/MIGRATION-WINDOWS.md) before uninstalling any 1.x version. An older installation can remove that profile even when you choose to keep data.

## Everyday controls

| Action | How |
| --- | --- |
| Find and reuse a transcript | Press **Ctrl+F**, type a word, then **Enter** to copy or **Ctrl+Enter** to open. |
| Keep a transcript | Star it. History keeps the latest 50 ordinary entries and your starred items. |
| Fix a name | Add a hint under **Words**. Use **Replacements** for a recurring phrase or **Spelling** on a history item. |
| Hold to talk | Enable **Ctrl+Alt+Space** under **Settings → Recording**. |
| Lower music while speaking | Choose a percentage of the current level under **Recording**. Manual volume changes take priority. |
| Recover a take | Open **To retry**. Listen or retry without automatically pasting a second time. |

## Choose where speech runs

- Local Whisper models use the CPU, Vulkan or optional NVIDIA CUDA. SenseVoice is also available. Check the title badge for the active backend. Install CUDA under **Settings → Speed**.
- Cloud speech uses OpenRouter. The model picker includes MAI Transcribe 2 and 2.5. Providers may bill transcription, fallbacks and early requests. **Prompting** is a separate, optional text request, even with local recognition.
- New recordings show timing in History. The time beside a selected model measures preparation. See [measurements and limitations](talkty2/MEASUREMENTS.md) before comparing engines.

Talkty stores history, recovery audio and saved tokens using Windows current-user protection. Explicit vocabulary and ordinary preferences are readable JSON. There is no usage analytics service. See the [privacy policy](PRIVACY_POLICY.txt) and [security reporting instructions](SECURITY.md).

## Project

The current Windows implementation is in [talkty2](talkty2). Its Rust workspace separates the portable text and audio rules, speech engines and Windows desktop integration. The [1.6.1 release](https://github.com/v2matosevic/Talkty/releases/tag/v1.6.1) preserves the earlier .NET application. The root solution and original installer directory are for that version.

[Release notes](docs/RELEASE-2.0.0.md) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [MIT license](LICENSE) · [Third-party notices](talkty2/NOTICE.md)
