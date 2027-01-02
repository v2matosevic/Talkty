# Talkty 2 for Windows

[Install](#install) · [Migrate](#move-from-talkty-1) · [Dictate](#dictate) · [Models](#models-and-speed) · [Words](#words-and-corrections) · [Troubleshooting](#troubleshooting)

## Install

1. Download the Windows x64 installer and its matching `.sha256` file from the [release page](https://github.com/v2matosevic/Talkty/releases). Windows 10 and 11 are supported. The installer is unsigned. Check its digest before opening it.
2. Run Setup as your normal user. If Setup reports missing libraries, install the [Microsoft Visual C++ x64 runtime](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-170) from Microsoft, then run Setup again.
3. Choose the optional desktop shortcut and sign-in startup. The Start menu entry opens the dashboard even when Talkty is already running. A normal sign-in starts a configured copy in the tray.
4. Choose **Models → On this PC** and download a model, or select **Cloud** and configure OpenRouter. A fresh profile opens the model picker. No speech models are bundled.

<img src="windows/first-run.png" width="370" alt="The initial download list, with Turbo Q5 selected">

To compare the installer with the release checksum, run this from the download directory in PowerShell. Use matching file names for other versions.

```powershell
$expected = (Get-Content .\TalktySetup-2.0.1.sha256 -Raw).Trim().Split(' ')[0]
$actual = (Get-FileHash .\TalktySetup-2.0.1.exe -Algorithm SHA256).Hash
if ($actual -ne $expected) { throw 'Checksum mismatch' }
```

The dashboard closes to the notification area. To exit, choose **Settings → Quit**. Change sign-in startup in **Settings → General**. If Windows has disabled Talkty under **Startup apps**, enable it there as well.

## Move from Talkty 1

**Read the [safe migration and backup guide](MIGRATION-WINDOWS.md) first.** On some upgraded 1.x installations, choosing to keep data did not protect the old profile.

Talkty 2 has a separate installer and profile. It never silently uninstalls the original app. Only one copy should own the dictation shortcut.

1. Disable startup in Talkty 1 and quit it from its tray menu. Finish or recover any memory-only recording before quitting.
2. Install Talkty 2. Open **Settings → Setup and updates → Import Talkty 1** if you want to bring over settings, protected cloud credentials, vocabulary, retained history and saved recordings. Read the confirmation. It can replace matching preferences.
3. Check **Recording** and choose your microphone and shortcut. The default shortcut is **Alt+Q**. The old device number, command shortcut and integrations are not migrated.
4. Select a model, dictate in a disposable text field, then confirm **History** and **To retry**. Models still in `%APPDATA%\Talkty\Models` can be reused. A configured custom model directory takes precedence.
5. Removing Talkty 1 is optional. Before doing so, make a verified backup outside both profile directories. Copy any models that Talkty 2 still uses. Decline removal of data, then verify the old profile again. Do not rely on the prompt alone.

The previous [1.6.1 installer and source](https://github.com/v2matosevic/Talkty/releases/tag/v1.6.1) remain available. Talkty 2 does not register Alt+W or run voice commands.

## Dictate

Put the caret where you want the result. Press **Alt+Q**, speak, then press it again. The small timer and eleven level bars follow the focused display. Five violet bars indicate processing. **Escape** cancels before delivery. A request accepted by a cloud provider may still be billed.

- Enable hold-to-talk in **Settings → Recording**. Hold **Ctrl+Alt+Space**, then release to finish.
- **Lower playback** requests the selected fraction of the current level. At 70% system volume, a 30% setting produces 21%. Talkty restores the previous level gradually unless you change it manually.
- Choose paste, clipboard or history-only output under **Settings → Delivery**. Keep the destination focused through delivery. If its identity or clipboard contents change, look in History before pasting manually.
- If enabled under Delivery, **Alt+Shift+Q** sends the latest result again. Auto-paste cannot confirm every receiving editor accepted the shortcut.
- A compatible local Hephaestus receiver can stage a draft for review. The receiver is optional and separate. No agent turn is sent by Talkty.

<img src="windows/recording.png" width="370" alt="Active dictation in the history window, with microphone level bars and timer">

## Models and speed

| Choice | Use it for | Requirements |
| --- | --- | --- |
| Turbo Q5 | A compact multilingual local model | Approximately 574 MB |
| Large v3 Turbo | Full Turbo weights | Approximately 1.6 GB |
| Large v3 | Larger local Whisper model | Approximately 3.1 GB |
| Small English models | English on a smaller machine | Choose an English-only model in the picker |
| MAI 2, MAI 2.5 and other cloud models | Hosted speech recognition | Internet, an OpenRouter key and provider access |

**Settings → Speed** controls local acceleration. Auto tries available accelerated backends before CPU. Install the optional CUDA pack there if you use a compatible NVIDIA card. A supported Vulkan driver can accelerate the standard installation. The badge shows the loaded backend. **Faster finish** allows local work during pauses. With Turbo Q5 and Careful mode off, Talkty also processes recordings longer than about 10 seconds in overlapping sections. The language detected in the first section applies to the whole recording. If the words at a join are ambiguous, it transcribes the recording again locally. Turn off Faster finish for a single pass after Stop. **Careful mode** can increase processing time.

You can start speaking while **Loading** or **Connecting** is visible. The active recording keeps the settings it started with. A model change waits until the take finishes. For up to 90 seconds after switching to cloud, the previously loaded local worker can be reused with the same configuration. Idle unloading is separate.

The time on the selected row measures preparation. Cloud selection checks or reuses a connection to OpenRouter. It cannot predict provider inference time. Hover a history result for time from Stop to text, before paste. Open the entry for request timing, including a retry or early-result indication when relevant. See [measurements](../talkty2/MEASUREMENTS.md).

## Words and corrections

**Words → Hints** biases supported recognizers. Personal terms take priority. Each model has its own hint format and limit. Unsupported providers can ignore hints. **Replacements** runs locally on the output from both local and cloud speech. For a recurring mistake, open a result and choose **Spelling**.

**Learned** uses repeated, distinctive case patterns in up to 50 recent retained entries. For example, it can restore a mixed-case name when the same letters were recognized in a different case. It does not learn arbitrary substitutions, monitor other applications or send learned spellings as provider hints. You can pause learning or suppress individual entries.

<img src="windows/words.png" width="370" alt="Personal spelling hints, replacements and learned words">

## History and recovery

Press **Ctrl+F**, type a word, and use the arrow keys to select a result. **Enter** copies it. **Ctrl+Enter** opens details with the original wording, if available. Star items to keep them beyond the 50 ordinary results.

Use **To retry** for a failed or flagged recording. A retry writes to History without automatically pasting. A local memory-only retry is lost on exit or replacement and cannot be submitted to a cloud model. Cloud recovery data is encrypted for the Windows user and can survive restart. Retrying cloud audio can incur another charge.

## Troubleshooting

| Symptom | Check |
| --- | --- |
| No recording | Open **Settings → Windows permissions**. Check the default input and use **Test microphone** under Recording. |
| Shortcut unavailable | Quit the earlier version or another app using it. Save a free shortcut in Recording. |
| No text in a target | Look in History. Refocus the editor and use Copy. Windows can prevent delivery across privilege levels. |
| Slow first local take | Wait for the backend badge. Confirm model storage, driver support and free GPU memory. |
| Cloud errors | Check the key, provider balance and model language. Try a local model for a new offline take. |
| No visible window | Search Start for Talkty or open it from the tray. |
| Interrupted download | Resume from Models. A failed digest check keeps the unverified file out of use. |

**Setup and updates** shows the installed version and lets you check for a release. Quit before installing an update. Uninstalling version 2 keeps its data. Read the [privacy policy](../PRIVACY_POLICY.txt) before sharing diagnostics.
