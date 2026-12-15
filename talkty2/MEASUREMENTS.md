# Windows 2.0 verification and timing

## How to read the numbers

- **Switch** measures local model preparation or contact with the public OpenRouter endpoint. Reusing an existing worker or connection can complete in under a millisecond. Selecting a cloud model does not run provider inference.
- **Total** measures Stop to text at the dashboard, before paste. A request can overlap recording when early recognition is enabled.
- **Cloud** is the final successful HTTP request, including transfer, provider work and response parsing. A retry or a backup can extend the overall wait.
- A **workflow** measurement includes settling the application and saving history. It can be longer than the time until text is visible.

## Synthetic checks

The reference desktop used a Ryzen 9 5950X and an NVIDIA RTX 3060 Ti with 8 GB of VRAM. The fixed English sentence in [fixtures.ps1](fixtures.ps1) was 8.24 seconds long. The tests used real Windows controls and isolated profiles.

| Workflow | First pass with a new worker | Warm pass | Warm pass |
| --- | ---: | ---: | ---: |
| Standard package, Turbo Q5, English | 8,064 ms | 372 ms | 353 ms |
| CUDA, Large v3 Turbo, automatic language | 3,124 ms | 505 ms | 475 ms |

A separate cold CUDA model load took 21 seconds. The recording meter changed 35 ms after selecting MAI 2.5 during an anonymous 1.84-second connection check. Both the subsequent cloud selection and the return to the same local worker displayed their ready states in 3 ms. These are individual observations under different cache and host conditions.

The native display check deliberately blocked the dashboard thread. The transparent overlay continued rendering, reaching 60 frames into the first second. Its level, elapsed time and processing pixels changed. The test also checked non-activating placement on three monitors. The workflow exercised navigation during recognition, tray and taskbar restoration, vocabulary, encrypted history, recovery, cancellation and natural worker shutdown.

The release candidate passed formatting, strict Clippy and 63 Rust tests locally. The archived .NET solution passed 430 tests. These checks do not certify every microphone, language, editor, graphics driver or clean Windows installation.

## Earlier comparison on the same machine

The pre-release recognition path sent the same synthetic English clip via Opus, using automatic language selection and default vocabulary. Order alternated across five rounds. MAI 2 had a 443 ms median with a 412–1,892 ms range. MAI 2.5 had a 476 ms median with a 451–502 ms range. All ten results matched the reference after ignoring punctuation and capitalization. These times exclude microphone capture, recovery persistence and paste. The recordings were synthetic. The repository contains no user recordings or private test logs.

Five short microphone checks returned the first buffer in 49–75 ms with no reported discontinuity. A separate set of five playback checks measured 10–14 ms from requesting attenuation to reading the target level. All five restored the original volume. That measurement excludes key dispatch and audible output latency.

Two pre-release workflow runs took more than 23 seconds despite subsecond recognition. Follow-up observations of the same executable from both storage locations did not reproduce the delay. Its cause is unresolved. A slow result should be investigated by stage before attributing it to a model.

For repeatable checks, see [the build guide](README.md). Never share private recordings or an entire profile in a public issue.
