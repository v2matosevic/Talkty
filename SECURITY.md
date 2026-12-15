# Security policy

The active Windows line is Talkty 2.x. The [1.6.1 release](https://github.com/v2matosevic/Talkty/releases/tag/v1.6.1) preserves the older Windows application and its source.

## Report privately

Email **matosevic.markom@gmail.com** with the affected version, Windows version, impact and minimal steps using synthetic input. Please do not disclose an unpatched vulnerability in a public issue. Never attach credentials, actual speech, a user profile or unredacted history.

## Trust boundaries

- Download releases from [the official repository](https://github.com/v2matosevic/Talkty/releases). Compare the published checksum. The checksum checks file integrity. The Windows installer is unsigned.
- Local recognition uses an isolated worker process and inherited pipes. The worker runs with the same user privileges as the app. It shares the user's trust boundary.
- Windows current-user protection covers history, saved credentials, cloud recovery recordings and review data. Explicit vocabulary and ordinary settings remain readable. Protect your Windows account and backups.
- OpenRouter and its providers receive cloud speech or text when the corresponding features are enabled. Pause recognition, retries and optional checks can cause more than one paid request.
- Clipboard software and destination applications may retain dictated text. Do not elevate Talkty to work around an application that blocks automatic delivery.

Read the [privacy policy](PRIVACY_POLICY.txt) for data handling, retention and removal.
