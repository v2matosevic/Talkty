# Talkty for Windows

Talkty is an open-source dictation app distributed under the MIT license. The program and its Windows installer are published at [github.com/v2matosevic/Talkty](https://github.com/v2matosevic/Talkty).

## Speech libraries

The standard x64 installer contains CPU and Vulkan versions of Whisper, the Opus encoder and the SenseVoice runtime. See `native-runtime.json` in the source tree for each package, library and SHA-256 digest. The following notices apply to these components.

- [Whisper.net runtime 1.9.0](https://github.com/sandrohanea/whisper.net) and [whisper.cpp](https://github.com/ggml-org/whisper.cpp), MIT. See `THIRD_PARTY_LICENSES`.
- [Opus 1.5.2](https://opus-codec.org/license/) from Concentus.Native.NetCore, BSD. See `notices/Opus-LICENSE.txt`.
- [sherpa-onnx 1.10.31](https://github.com/k2-fsa/sherpa-onnx/tree/v1.10.31), Apache 2.0. See `notices/sherpa-onnx-LICENSE.txt`.
- [ONNX Runtime](https://github.com/microsoft/onnxruntime/tree/8f5c79cb63f09ef1302e85081093a3fe4da1bc7d), MIT and third-party notices. See `notices/onnxruntime-LICENSE.txt` and `notices/onnxruntime-ThirdPartyNotices.txt`.

The file `licenses.txt` lists the locked Rust dependencies and available notices. The shared `THIRD_PARTY_LICENSES` includes notices for older Windows components as well. Model downloads and the optional NVIDIA CUDA pack have their own upstream terms. No CUDA libraries or speech models ship inside the standard installer.

## Your data

The microphone opens for a recording or an explicit mic check. Local speech recognition works offline once a model is on disk. Selecting configured cloud speech can contact OpenRouter's public model list without a key or speech. Transcription sends audio to OpenRouter and its providers. Optional early recognition, backup, retries, prompting and checks may each incur charges. Prompting can send text even with a local speech model.

Talkty stores settings under `%APPDATA%\Talkty2`. Windows protects history, per-take timing details, recovery audio, saved tokens, pending drafts and review results for the current user. Other preferences and explicit vocabulary are ordinary JSON. The clipboard and receiving application can retain text. Uninstalling Talkty keeps your profile and downloaded models.

Read [the privacy policy](https://github.com/v2matosevic/Talkty/blob/main/PRIVACY_POLICY.txt) for details.
