# Talkty 2.0.2 for Windows

This update fixes recognition errors introduced with Turbo Q5 in 2.0.1. Short pauses could end a sentence too early or make part of a dictation switch to another language.

Talkty now transcribes recordings under about 10 seconds as a whole. Longer recordings are still processed while you speak, in larger overlapping sections that keep one language. If the sections do not match clearly, Talkty transcribes the original recording again on your PC.

If you dictate in only one language, choose it in Settings instead of automatic detection. No additional model or paid service is required.

## Install or update

Download the unsigned Windows x64 installer and its SHA-256 file from the [release](https://github.com/v2matosevic/Talkty/releases/tag/v2.0.2). [Verify the checksum](https://github.com/v2matosevic/Talkty/blob/v2.0.2/docs/TALKTY-2.md) before running Setup. Finish any memory-only retries before quitting Talkty 2. Run Setup over your existing installation to keep settings, models and history.

If you still use Talkty 1, quit it and disable its sign-in startup. Talkty 2 installs separately. You can leave version 1 installed. [Back up the complete old profile](https://github.com/v2matosevic/Talkty/blob/v2.0.2/docs/MIGRATION-WINDOWS.md) before uninstalling it. Older uninstallers can remove your data even when you choose Keep Data.

Talkty is [MIT licensed](https://github.com/v2matosevic/Talkty/blob/v2.0.2/LICENSE). [Build from source](https://github.com/v2matosevic/Talkty/blob/v2.0.2/talkty2/README.md).
