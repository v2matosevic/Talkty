# Building Talkty for Windows

The current app is a Rust workspace. You can build and package it without an installation of Talkty 1, the .NET SDK, an API key, a microphone or a GPU.

- [core](core) contains model metadata, settings, text cleanup, audio rules, pause matching and vocabulary. It forbids unsafe code and has no Windows dependency.
- [engine](engine) implements the local speech worker, native recognizer adapters, Opus encoding and OpenRouter requests. The worker communicates over inherited pipes.
- [windows](windows) owns Win32 windows, tray and hotkeys, WASAPI capture, playback, focus checks, encrypted storage, downloads and delivery.
- A port can reuse the core. It needs its own device, native loading, secure storage, tray, shortcuts, delivery, packaging and end-to-end testing.

## Toolchain

Use Windows x64, PowerShell 7.2 or newer, Rust 1.94 with the MSVC toolchain, Visual Studio C++ Build Tools, a Windows SDK and the [Microsoft Visual C++ x64 runtime](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-170). Install Inno Setup 6 for the optional installer build. Rustfmt and Clippy are used by CI. The icon is checked in under the legacy project's Resources directory.

```powershell
git clone https://github.com/v2matosevic/Talkty.git
Set-Location Talkty/talkty2
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
./package.ps1
if ($LASTEXITCODE) { throw 'Build failed' }
& ./dist/Talkty2/Talkty.exe --show
```

The packaged layout matters. A bare Cargo build does not put the native libraries next to the executable. The default destination is `dist/Talkty2`. Start the executable with no arguments to respect the manual launch preference. The Start menu passes `--show`. Windows sign-in passes `--startup` and a configured app starts in the tray. Subsequent launches use the existing desktop instance.

### Speech libraries

[restore-runtime.ps1](restore-runtime.ps1) reads [native-runtime.json](native-runtime.json). It uses the local NuGet cache or retrieves four fixed archives from nuget.org, verifies SHA-256, extracts the twelve named x64 libraries and checks every library digest. No NuGet build scripts run. The same file checks apply to an explicit `-RuntimeRoot`.

| Component | Source package |
| --- | --- |
| CPU Whisper | [Whisper.net.Runtime 1.9.0](https://www.nuget.org/packages/Whisper.net.Runtime/1.9.0) |
| Vulkan Whisper | [Whisper.net.Runtime.Vulkan 1.9.0](https://www.nuget.org/packages/Whisper.net.Runtime.Vulkan/1.9.0) |
| Opus | [Concentus.Native.NetCore 1.5.2](https://www.nuget.org/packages/Concentus.Native.NetCore/1.5.2) |
| SenseVoice and ONNX Runtime | [sherpa-onnx win-x64 1.10.31](https://www.nuget.org/packages/org.k2fsa.sherpa.onnx.runtime.win-x64/1.10.31) |

Review [third-party notices](NOTICE.md) and model terms before redistributing. The public installer excludes CUDA and model weights. On compatible NVIDIA systems, use **Settings → Speed** to install the separate, hash-checked CUDA pack. The optional local-only `-BundleCuda` layout requires an explicit matching runtime directory.

### Installer

```powershell
./package.ps1 -Installer
if ($LASTEXITCODE) { throw 'Installer build failed' }
Get-Content ./dist/TalktySetup-2.0.2.sha256
```

The packager checks that [Cargo.toml](Cargo.toml), [version.txt](../version.txt) and the executable agree. It writes the payload manifest to `dist/Talkty2.payload.json`, gathers license notices and rejects unknown files. With `-Installer` it also writes a versioned Inno installer and SHA-256 sidecar. Use one `-TargetDir` for repeated builds and the corresponding Cargo `--target-dir` if you move the build cache. Packaging does not install or publish anything.

## Verification

Run the following from this directory. The offline render path uses synthetic history, no microphone, no shared clipboard writes and no provider calls.

```powershell
$exe = './dist/Talkty2/Talkty.exe'
& $exe --verify-ui evidence/ui | Out-Host
if ($LASTEXITCODE) { throw 'Native rendering failed' }
```

Inspect the PNGs. The harness exercises edit fields, the first-run model picker, both recording stages, high DPI and placement on each connected monitor. It stalls the dashboard on purpose to verify the independent overlay.

For an offline workflow test, generate the two fixed English clips with Windows speech synthesis. Supply a directory containing the corresponding verified model files. The first run below uses Turbo Q5 and the second uses Large v3 Turbo.

```powershell
./fixtures.ps1
$models = Join-Path $env:APPDATA 'Talkty2/Models'
& $exe --verify-flow $models evidence/voice0.wav evidence/q5 | Out-Host
if ($LASTEXITCODE) { throw 'Q5 flow failed' }
& $exe --verify-flow $models evidence/voice0.wav evidence/turbo --turbo | Out-Host
if ($LASTEXITCODE) { throw 'Turbo flow failed' }
```

These tests use an isolated profile, native controls and the real speech worker. They verify navigation while busy, preserving vocabulary drafts, search, pins, encrypted history and recovery, cancellation and natural worker shutdown.

For local Turbo Q5 timing with automatic language detection, replay synthetic mono PCM16 16 kHz WAV files at recording speed. The CUDA directory needs the optional CUDA pack. The example uses an isolated profile, warms the model once and reports recognition wait after the last packet. It excludes microphone shutdown, text cleanup and paste. The output includes the transcript and a second row that decodes the same audio in one pass. The two texts should match closely. Only supply test speech.

```powershell
cargo run --locked --release --example stream -- "$env:APPDATA/Talkty2/cuda13" $models evidence/voice0.wav evidence/voice1.wav
```

With Faster finish enabled and Careful mode off, Turbo Q5 starts after 200 ms of quiet. A take shorter than 10 seconds is always decoded whole. The early result is used only if speech has ended. In a longer take, a window is kept at a pause once it holds 10 seconds, or after 14 seconds without a pause. Each window shares at least four seconds of speech with the next one. Kept windows detect the language independently and must agree. A disputed number or negation at a join also needs the full recording. Do not cut at hesitations. Short pieces lose the context the decoder needs to choose the language and end sentences correctly. An ambiguous join or a capture gap sends the complete recording through the selected local model. Turning Faster finish off returns to a single pass. With vocabulary enabled, local Turbo Q5 adds technical names to the English and automatic language prompts when space remains. Cloud requests are unchanged.

The following diagnostics have different scopes. Use them only when you intend their effects.

| Option | Effect |
| --- | --- |
| `--verify-switch <models> <output>` | Loads Turbo, selects MAI 2.5 and MAI 2, then returns to Turbo. Makes an anonymous HEAD to OpenRouter. No credentials or speech. Add `--expire` to check release of the retained worker. |
| `--verify-access` | Enumerates inputs, briefly registers and releases the default shortcut, opens and releases the clipboard without copying, and checks startup and encrypted storage access. Quit Talkty before this check. |
| `--timings` | Reads the signed-in user's encrypted history and writes up to 20 metadata-only lines to the console. Includes dates, known model identifiers and timings. Review before sharing. |

The examples under `windows/examples` include opt-in hardware and paid diagnostics. Do not use personal recordings as test fixtures. The mic example opens the default device. The playback example changes the real volume. Clipboard checks use a synthetic baseline and require an empty clipboard. The real-shortcut variant focuses an isolated test field. Paid examples use protected credentials and can incur costs. CI never invokes these examples.

## Release procedure

1. Bump the workspace and lockfile versions and root `version.txt`. Update the changelog, migration and privacy notes. Leave the live `version.json` feed at the published version.
2. Run the tests and package checks. Commit the reviewed source and obtain passing GitHub CI for that revision.
3. Build the installer from the exact revision in a clean staging directory. Check all installed payload hashes, the normal-user shortcut, startup behavior, correct backend and retained data. Keep verification data out of Git.
4. Stage the installer and matching checksum in a draft release. Download the assets again and verify both. Publish a stable tag at the tested revision only when authorized.
5. Check the public tag, Latest pointer, anonymous installer download and checksum before updating the feed. Keep the optional CUDA asset separate. Run CI for the feed change.

The [user guide](../docs/TALKTY-2.md) describes the default profile and migration. [Measurements](MEASUREMENTS.md) explain the timings. The .NET solution and [older installer](../installer/RELEASE.md) remain frozen at the final 1.x version.
