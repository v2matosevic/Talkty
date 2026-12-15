# Talkty 2.0.0 for Windows

Talkty 2 is a native Rust rewrite for Windows 10 and 11 x64. Press **Alt+Q** once to record and again to transcribe. The default local recognizer works offline after the first model download.

## Install or upgrade

Download `TalktySetup-2.0.0.exe` and `TalktySetup-2.0.0.sha256` from the [GitHub release](https://github.com/v2matosevic/Talkty/releases/tag/v2.0.0). The installer is unsigned. Compare the SHA-256 digest before running it. Setup installs per user, creates a Start menu entry and offers optional sign-in startup and a desktop shortcut. It checks for the Microsoft Visual C++ x64 runtime.

If you use Talkty 1, turn off its sign-in startup and quit it first. Version 2 has a separate profile. You can import the old settings and history from **Setup and updates**. Uninstallation is optional. [Back up and verify the entire old profile](MIGRATION-WINDOWS.md) before removing 1.x. Earlier upgrade chains may still delete it even if you choose to keep your data. [Installation and migration guide](TALKTY-2.md)

## Changes since 1.6.1

- History opens first on a configured installation. Search, pin, copy or inspect an original result. A fresh installation without a model opens the model picker.
- The timer and volume bars follow the focused display. Recording and transcription use different visual states. The overlay has its own rendering thread.
- Recording can start while a model is loading. An available local worker stays warm for 90 seconds after switching to cloud. The interface shows preparation and recognition times separately.
- Optional playback reduction starts before microphone initialization. The return ramp respects manual volume changes.
- Personal hints and replacement rules work across engines. A local learner can restore recurring capitalization without adding those learned terms to cloud prompts.
- Windows current-user protection covers history, saved credentials and cloud recovery data. Automatic delivery checks for focus or clipboard changes. Recovery does not automatically paste a second time.
- The old Alt+W command mode is retired. Optional compatible ADE drafts are staged for review.

## Privacy and limitations

Local speech is the default. Cloud transcription, retries, prompting and optional checks use your OpenRouter account and may cost money. Selecting configured cloud speech can make an anonymous connection check. A paid speech request during a pause can start before Stop if you opt in.

The standard installer includes CPU and Vulkan backends. CUDA is a separate download under **Settings → Speed**. Cold model startup, device scheduling and provider response times vary. Auto-paste cannot verify every receiving application. If a target is ambiguous, check History. A memory-only recovery is lost on exit.

See [verification and timing notes](../talkty2/MEASUREMENTS.md), [privacy](../PRIVACY_POLICY.txt) and the [build guide](../talkty2/README.md).

## Release record

Published on 15 December 2026 at 18:47 UTC. The [v2.0.0 tag](https://github.com/v2matosevic/Talkty/tree/v2.0.0) points to [e58beb2](https://github.com/v2matosevic/Talkty/commit/e58beb22fef678118ee1e1a305b2e1cf2030e9b0). [Rust CI](https://github.com/v2matosevic/Talkty/actions/runs/49617923103) passed on Windows and for the portable core on macOS and Linux. [Legacy CI](https://github.com/v2matosevic/Talkty/actions/runs/49617923122) also passed.

The [Windows installer](https://github.com/v2matosevic/Talkty/releases/download/v2.0.0/TalktySetup-2.0.0.exe) is 12,794,754 bytes. Its [SHA-256](https://github.com/v2matosevic/Talkty/releases/download/v2.0.0/TalktySetup-2.0.0.sha256) is `fe6af2f5ec935059adb38a4bf1b07c4ece5decc1c2862e665d54c28f20183faa`. Both assets were downloaded again from the draft and the public release. The downloaded files matched the local originals.

The installer returned zero on an existing Windows user account. All 21 installed files matched their build manifest. Windows Explorer launched the sign-in command in the tray. Both the desktop and Start menu shortcuts reopened the existing process. CUDA, the recording shortcut, encrypted storage access and the retained user profile were checked. This was an installation on an existing machine, without rebooting or performing a fresh Windows installation.
