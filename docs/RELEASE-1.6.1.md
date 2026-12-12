# Talkty 1.6.1 for Windows

This release includes all desktop changes since the public 1.5.0 release, including
the intermediate local 1.6.0 build. It targets Windows 10 and 11 on x64.

Published on 12 December 2026 at 01:25 UTC. [Download the Windows installer](https://github.com/v2matosevic/Talkty/releases/download/v1.6.1/TalktySetup-1.6.1.exe)
or [get the checksum](https://github.com/v2matosevic/Talkty/releases/download/v1.6.1/TalktySetup-1.6.1.sha256).

## What changed

Press `Alt+Q` to start and stop, or enable **Hold Ctrl+Alt+Space to dictate**.
Capture begins before the output volume fades. Stop signals the recorder before
working with the foreground window, volume and clipboard. Escape remains available
through recognition and prompt refinement. Once delivery begins, Escape cannot
recall text or a submitted command.

Open **To retry** to listen back, retry or discard. When a local take fails, Talkty
can keep its untrimmed audio in memory. The same safeguard applies to an ordinary
local dictation with at least 15 seconds of trimmed audio and at most 15 output
characters. A short result can be correct, so Talkty still delivers the text.
One local retry is kept at a time. Quitting or replacing it loses that audio.
A retry uses the complete available recording and never automatically pastes
or dispatches a command. A memory-only local recording cannot be sent to a
cloud recognition model by changing Settings.

History now supports spelling corrections and **Copy original** when cleanup
changes the recognized text beyond adding a final period. The original is the
engine result after local segment joining. Prompting history also keeps the text
used to create the prompt. Common paths, terminal commands and URLs are protected
from prose punctuation. A stand-alone spoken closing can survive filtering.
Language options follow the model catalog. Empty user dictionaries persist.

Talkty checks the focused control and clipboard revision before auto-paste.
A successful shortcut submission cannot confirm insertion into a particular
editor. Tray actions are guarded during shutdown. Routine logging uses a bounded
background queue. Heavy I/O can cause older diagnostic events to be dropped.

## Privacy, integrations and costs

Local recognition remains the default. Cloud transcription sends audio to
OpenRouter and its providers. A backup can submit the same audio to another
provider. Recognition during pauses can start a billable cloud request before
Stop. Prompting and optional planning and fidelity checks can send text and
incur additional charges.

Cloud recovery files use Windows current-user encryption. Successful history
persistence retires the recovery copy, including for voice commands. History is
an ordinary local file and may include the original wording. Routine recognition
logs now use counts and timings. Older logs can contain dictated text and are
unaffected by the upgrade or clearing History. See [the privacy policy](../PRIVACY_POLICY.txt).

Optional command delivery needs a compatible local service. Direct delivery to an
ADE draft needs a compatible capture receiver. Neither service is bundled. The
standalone CUDA pack is unchanged. The installer includes Vulkan, CPU and Opus.

## Verification and limits

The [tagged source](https://github.com/v2matosevic/Talkty/tree/v1.6.1) is
`e7957a7257fa9558568e0b09312b34415178143a`. Both the isolated local
Release build and [GitHub Windows CI](https://github.com/v2matosevic/Talkty/actions/runs/48912286888)
passed all 430 tests with zero build warnings or errors. A timing-dependent
test now waits for the decoder callback before exercising Escape. All cancellation
assertions remain in place. The spelling, recording recovery, history, behavior
settings and overlay views were inspected in offscreen WPF renders.

The standard self-contained installer has 492 payload files and is 61,623,228
bytes. Its SHA-256 is `3ed41477b628f5212186fb8dbf6de13e29fbc3eb7cdfcfc844a8153d3f07523c`.
All staged file hashes matched the manifest. The installer and checksum were
downloaded and verified both from the draft and anonymously after publication.
GitHub Latest and the tag pointed to the tested revision. Controlled uninstall
fixtures preserved their settings on Keep and removed them on Remove.
Both installer and uninstaller runs returned zero in each case.

A controlled English recording of
63.57 seconds preserved all 165 normalized reference words on three local
Large Turbo CUDA runs. This does not measure typical accuracy, Croatian speech
or real microphone timing. An in-place upgrade of the local candidate preserved
settings, history and existing recovery files. Registration, startup, shortcut
registration and live paste reports were checked. The public package was rebuilt
from the committed source. Its hashes differ from the earlier local candidate.
The rebuilt DLL was checked directly with paths, commands and literal closing lines.

The local recognition wait has a 30-second budget that includes waiting for the
engine. Native work can take longer to release the decoder. Disk writes, the
microphone driver, a cold model, network delays and clipboard contention can still
delay a take. The changes do not establish that all intermittent freezes are fixed.
The installer is unsigned. A full clean-machine installation and uninstallation
test has not been performed.
