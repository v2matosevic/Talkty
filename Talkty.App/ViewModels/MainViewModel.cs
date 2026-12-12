using System.Collections.ObjectModel;
using System.Windows;
using System.ComponentModel;
using System.Windows.Data;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Talkty.App.Models;
using Talkty.App.Services;
using Version2.Capture;

namespace Talkty.App.ViewModels;

public partial class MainViewModel : ObservableObject, IDisposable
{
    private bool _disposed;
    private CancellationTokenSource? _playback;
    private RecoverableRecording? _playingRecording;
    private bool _startingRecording;
    private float _latestAudioLevel;
    private int _audioUpdatePending;
    private Task _historySaveTask = Task.CompletedTask;
    internal Task PendingHistorySave => _historySaveTask;
    private readonly RecordingRecoveryStore _recoveryStore;
    public ObservableCollection<RecoverableRecording> RecoverableRecordings { get; } = [];

    private readonly ISettingsService _settingsService;
    private readonly IAudioCaptureService _audioCaptureService;
    private readonly ITranscriptionService _transcriptionService;
    private readonly IClipboardService _clipboardService;
    private readonly IUpdateService _updateService;
    private readonly IVolumeDuckingService? _volumeDuckingService;
    private readonly IAutoPasteService _autoPasteService;
    private readonly IPromptRefinementService? _promptRefinementService;
    private readonly IPromptFidelityService? _promptFidelityService;
    private readonly PromptClassifier? _promptClassifier;
    private readonly IVoiceCommandService? _voiceCommandService;

    /// <summary>Armed by the command hotkey for the NEXT recording only.</summary>
    private bool _pendingCommandMode;

    /// <summary>Whether the recording currently running is a command, not dictation.</summary>
    private bool _commandModeRecording;
    private string _commandOperationId = Guid.NewGuid().ToString("D");
    private readonly CaptureClient? _captureClient;
    private CaptureDestination? _captureDestination;
    private CaptureDestination? _recordingCaptureDestination;
    public string CaptureDestinationLabel => _captureDestination?.Label ??
        (!_settingsService.Settings.CopyToClipboard ? "History only" : _settingsService.Settings.AutoPaste ? "At the cursor" : "Clipboard");
    public string CaptureDestinationHint => _captureDestination != null ? "Review in ADE before sending" :
        (!_settingsService.Settings.CopyToClipboard ? "Keep the text in Talkty" : _settingsService.Settings.AutoPaste ? "Paste into the focused app" : "Copy without changing app focus");
    public string RecognitionModeLabel => _settingsService.Settings.ModelProfile.IsCloud() ? "Cloud" : "Local";
    public void SelectCaptureDestination(CaptureDestination? destination)
    { _captureDestination = destination; OnPropertyChanged(nameof(CaptureDestinationLabel)); OnPropertyChanged(nameof(CaptureDestinationHint)); }

    // Linked across a single recording -> transcription cycle. ESC cancels it mid-flight,
    // which aborts both the NAudio capture (if still recording) and the Whisper decode.
    private CancellationTokenSource? _transcriptionCts;

    [ObservableProperty]
    private string _statusText = "Ready";

    [ObservableProperty]
    private string _modelProfileDisplay = "Low";

    [ObservableProperty]
    private bool _isListening;

    [ObservableProperty]
    private bool _isTranscribing;

    [ObservableProperty]
    private bool _isModelLoaded;

    [ObservableProperty]
    private bool _isModelLoading;

    [ObservableProperty]
    private string _backendInfo = "";

    [ObservableProperty]
    private float _audioLevel;

    /// <summary>
    /// When true, the completed transcription is expanded into a structured coding-agent prompt
    /// before output. Snapshotted from Settings for each ordinary recording.
    /// </summary>
    [ObservableProperty]
    private bool _promptMode;

    [ObservableProperty]
    private ObservableCollection<TranscriptionHistoryItem> _history = [];
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasHistorySearch))]
    private string _historySearch = "";
    public bool HasHistorySearch => !string.IsNullOrWhiteSpace(HistorySearch);
    public ICollectionView HistoryView => CollectionViewSource.GetDefaultView(History);
    partial void OnHistoryChanged(ObservableCollection<TranscriptionHistoryItem> value)
    {
        OnPropertyChanged(nameof(HistoryView));
        OnHistorySearchChanged(HistorySearch);
    }
    partial void OnHistorySearchChanged(string value)
    {
        var query = value.Trim();
        HistoryView.Filter = query.Length == 0 ? null : item => item is TranscriptionHistoryItem history &&
            (history.Text.Contains(query, StringComparison.OrdinalIgnoreCase) || history.Transcription.Contains(query, StringComparison.OrdinalIgnoreCase));
    }

    // Update notification
    [ObservableProperty]
    private bool _updateAvailable;

    [ObservableProperty]
    private string _latestVersion = "";

    [ObservableProperty]
    private string _updateDownloadUrl = "";

    public string CurrentVersion => _updateService.CurrentVersion;

    public event EventHandler? RequestShowOverlay;
    public event EventHandler? RequestHideOverlay;

    /// <summary>
    /// Progress of a spoken command, for the pill. Raised with his own words
    /// first, then with whatever the daemon says happened, so the overlay can
    /// show the whole thing instead of vanishing into a toast.
    /// </summary>
    public event EventHandler<CommandProgressEventArgs>? CommandProgress;

    /// <summary>
    /// Words heard so far, while he is still speaking. A preview for the pill,
    /// never the text that leaves this app.
    /// </summary>
    public event EventHandler<string>? LivePreview;
    public event EventHandler? RequestShowSettings;
    public event EventHandler<ToastEventArgs>? RequestShowToast;
    // The global Escape registration follows cancellation eligibility, not the mic.
    public event EventHandler? CancellationAvailable;
    public event EventHandler? CancellationEnded;
    private bool _canCancel;
    private void SetCancellationAvailable(bool value)
    {
        if (_canCancel == value) return;
        _canCancel = value;
        (value ? CancellationAvailable : CancellationEnded)?.Invoke(this, EventArgs.Empty);
    }

    public MainViewModel(
        ISettingsService settingsService,
        IAudioCaptureService audioCaptureService,
        ITranscriptionService transcriptionService,
        IClipboardService clipboardService,
        IUpdateService? updateService = null,
        IVolumeDuckingService? volumeDuckingService = null,
        IAutoPasteService? autoPasteService = null,
        IPromptRefinementService? promptRefinementService = null,
        RecordingRecoveryStore? recoveryStore = null,
        IPromptFidelityService? promptFidelityService = null,
        IVoiceCommandService? voiceCommandService = null,
        PromptClassifier? promptClassifier = null,
        VoiceDaemonLauncher? daemonLauncher = null,
        CaptureClient? captureClient = null)
    {
        Log.Info("MainViewModel constructor starting");

        _settingsService = settingsService;
        _voiceCommandService = voiceCommandService;
        _captureClient = captureClient;
        _daemonLauncher = daemonLauncher ?? new VoiceDaemonLauncher();
        _recoveryStore = recoveryStore ?? new RecordingRecoveryStore();
        foreach (var recording in _recoveryStore.Load()) RecoverableRecordings.Add(recording);
        _audioCaptureService = audioCaptureService;
        _transcriptionService = transcriptionService;
        _clipboardService = clipboardService;
        _updateService = updateService ?? new UpdateService();
        _volumeDuckingService = volumeDuckingService;
        _autoPasteService = autoPasteService ?? throw new ArgumentNullException(nameof(autoPasteService));
        _promptRefinementService = promptRefinementService;
        _promptFidelityService = promptFidelityService;
        _promptClassifier = promptClassifier;
        if (_promptFidelityService != null)
            _promptFidelityService.ConcernRaised += OnFidelityConcernRaised;

        _audioCaptureService.AudioLevelChanged += OnAudioLevelChanged;
        Log.Debug("AudioLevelChanged event handler attached");

        // Fire-and-forget startup load. Top-level try/catch inside the method is the only
        // safety net — don't convert to await; the constructor can't be async.
        _ = LoadSettingsAndModelAsync();
        Log.Info("MainViewModel constructor completed");
    }

    private async Task LoadSettingsAndModelAsync()
    {
        try
        {
            Log.Info("LoadSettingsAndModel starting");

            // Settings are already loaded — MainWindow calls Load() before constructing this
            // ViewModel. Re-loading here was a redundant disk read + deserialize at startup.
            var settings = _settingsService.Settings;
            _transcriptionService.SetCloudFallback(settings.CloudFallbackModel);
            Log.Debug($"Settings loaded. ModelProfile: {settings.ModelProfile}, Mic: {settings.SelectedMicrophoneId ?? "default"}");

            ModelProfileDisplay = settings.ModelProfile.GetDisplayName();

            if (!string.IsNullOrEmpty(settings.SelectedMicrophoneId))
            {
                _audioCaptureService.SelectDevice(settings.SelectedMicrophoneId);
                Log.Debug($"Audio device selected: {settings.SelectedMicrophoneId}");
            }

            // Initialize volume ducking level from settings
            if (_volumeDuckingService != null)
            {
                _volumeDuckingService.DuckLevel = settings.VolumeDuckLevel;
                Log.Debug($"Volume duck level set to: {settings.VolumeDuckLevel:P0}");
            }

            // Load persisted history
            LoadPersistedHistory();

            // Pre-set vocabulary prompt so the processor is built with it from the start
            // (avoids a processor rebuild on the first transcription). English-only — must
            // match the per-transcription gate or the first transcription forces a rebuild.
            _transcriptionService.SetVocabularyPrompt(VocabularyPromptBuilder.Build(settings));

            // Pre-set the language too — same reason as the vocabulary prompt: the processor
            // must be built with the language actually used at transcription time, or the
            // first transcription after every (re)load pays a full processor rebuild.
            _transcriptionService.SetLanguageHint(settings.AutoDetectLanguage ? "auto" : settings.Language);

            // Forward the decrypted cloud API key to the transcription engine AND the prompt
            // refiner — both call OpenRouter.
            var cloudKey = ApiKeyProtector.Unprotect(settings.OpenRouterApiKeyEncrypted);
            _transcriptionService.SetCloudApiKey(cloudKey);
            _promptRefinementService?.SetApiKey(cloudKey);
            _promptRefinementService?.SetModel(settings.PromptingModel);

            // The fidelity check reuses the SAME OpenRouter connection — no second credential.
            if (_promptFidelityService != null)
            {
                _promptFidelityService.SetApiKey(cloudKey);
                _promptFidelityService.Mode = settings.PromptFidelity;
            }
            _promptClassifier?.SetApiKey(cloudKey);

            _transcriptionService.SetIdleUnload(settings.UnloadModelWhenIdle);

            await LoadModelAsync(settings.ModelProfile, settings.UseGpu);
            if (_disposed) return;

            // Check for updates in background (non-blocking)
            _ = CheckForUpdatesAsync();
        }
        catch (Exception ex)
        {
            Log.Error("LoadSettingsAndModel failed — app may be in degraded state", ex);
            StatusText = "Startup error — check settings";
        }
    }

    public async Task CheckForUpdatesAsync()
    {
        try
        {
            var updateInfo = await _updateService.CheckForUpdatesAsync();
            if (updateInfo?.UpdateAvailable == true)
            {
                UpdateAvailable = true;
                LatestVersion = updateInfo.LatestVersion;
                UpdateDownloadUrl = updateInfo.DownloadUrl;
                Log.Info($"Update available: v{updateInfo.LatestVersion}");
            }
        }
        catch (Exception ex)
        {
            Log.Warning($"Update check failed: {ex.Message}");
        }
    }

    private void LoadPersistedHistory()
    {
        try
        {
            var entries = _settingsService.LoadHistory();
            foreach (var entry in entries.Take(Constants.MaxHistoryEntries))
            {
                History.Add(new TranscriptionHistoryItem
                {
                    Text = entry.Text,
                    RawTranscription = entry.RawTranscription,
                    OriginalRecognition = entry.OriginalRecognition,
                    Timestamp = entry.Timestamp,
                    Duration = TimeSpan.FromSeconds(entry.DurationSeconds)
                });
            }
            Log.Info($"Loaded {History.Count} history entries from disk");
        }
        catch (Exception ex)
        {
            Log.Error("Failed to load history from disk", ex);
        }
    }

    private Task<bool> QueueHistorySave()
    {
        // Snapshot on the UI thread, then persist in order. Enumerating History on a
        // worker could race with Clear/Delete, and older writes could resurrect entries.
        var entries = History.Select(h => new TranscriptionHistoryEntry
            {
                Text = h.Text,
                RawTranscription = h.RawTranscription,
                OriginalRecognition = h.OriginalRecognition,
                Timestamp = h.Timestamp,
                DurationSeconds = h.Duration.TotalSeconds
            }).ToList();
        var saved = _historySaveTask.ContinueWith(_ =>
        {
            try { _settingsService.SaveHistory(entries); return true; }
            catch (Exception ex) { Log.Error("Failed to save history to disk", ex); return false; }
        }, CancellationToken.None, TaskContinuationOptions.None, TaskScheduler.Default);
        _historySaveTask = saved;
        return saved;
    }

    public async Task LoadModelAsync(ModelProfile profile, bool useGpu = false)
    {
        Log.Info($"LoadModelAsync starting for profile: {profile}, UseGpu: {useGpu}");

        // Cloud profiles have no local file, no GPU, no download — handle separately.
        if (profile.IsCloud())
        {
            await LoadCloudModelAsync(profile);
            return;
        }

        var modelPath = _settingsService.GetModelPath(profile);
        Log.Debug($"Model path: {modelPath}");

        if (!_settingsService.ModelExists(profile))
        {
            Log.Warning($"Model file not found: {profile.GetModelFileName()}");
            StatusText = $"Model not found: {profile.GetModelFileName()}";
            BackendInfo = $"Please place model in: {_settingsService.GetModelsDirectory()}";
            IsModelLoaded = false;
            return;
        }

        IsModelLoading = true;
        StatusText = useGpu ? "Loading model (GPU)..." : "Loading model...";
        Log.Info($"Loading model... GPU: {useGpu}");

        try
        {
            var startTime = DateTime.Now;
            var loaded = await _transcriptionService.LoadModelAsync(profile, modelPath, useGpu);
            if (_disposed) return;
            IsModelLoaded = loaded;
            var elapsed = DateTime.Now - startTime;

            if (IsModelLoaded)
            {
                Log.Info($"Model loaded successfully in {elapsed.TotalSeconds:F1}s. Backend: {_transcriptionService.BackendInfo}");
                StatusText = "Ready";
                BackendInfo = _transcriptionService.BackendInfo ?? "";
                ModelProfileDisplay = profile.GetDisplayName();

                // Show success toast with backend info
                var backendType = (BackendInfo.Contains("CUDA", StringComparison.OrdinalIgnoreCase) ||
                                   BackendInfo.Contains("Vulkan", StringComparison.OrdinalIgnoreCase)) ? "GPU" : "CPU";
                RequestShowToast?.Invoke(this, new ToastEventArgs
                {
                    Message = $"Model loaded: {profile.GetDisplayName()} ({backendType})",
                    Type = ToastType.Success,
                    DurationMs = 3000
                });
            }
            else
            {
                Log.Error($"Failed to load model. Info: {_transcriptionService.BackendInfo}");
                StatusText = "Failed to load model";
                BackendInfo = _transcriptionService.BackendInfo ?? "";

                // Show error toast
                RequestShowToast?.Invoke(this, new ToastEventArgs
                {
                    Message = "Failed to load model - check settings",
                    Type = ToastType.Warning,
                    DurationMs = 4000
                });
            }
        }
        finally
        {
            IsModelLoading = false;
        }
    }

    /// <summary>
    /// Loads a cloud (OpenRouter) profile: no download or file check — just validates the
    /// API key and marks the remote model ready. Requires an OpenRouter key in Settings.
    /// </summary>
    private async Task LoadCloudModelAsync(ModelProfile profile)
    {
        Log.Info($"LoadCloudModelAsync for {profile} ({profile.GetOpenRouterModelId()})");

        var apiKey = ApiKeyProtector.Unprotect(_settingsService.Settings.OpenRouterApiKeyEncrypted);
        _transcriptionService.SetCloudApiKey(apiKey);

        if (string.IsNullOrWhiteSpace(apiKey))
        {
            Log.Warning("Cloud model selected but no OpenRouter API key configured");
            StatusText = "Add your OpenRouter API key in Settings";
            BackendInfo = "Cloud model needs an API key";
            IsModelLoaded = false;
            RequestShowToast?.Invoke(this, new ToastEventArgs
            {
                Message = "Add your OpenRouter API key in Settings to use cloud models",
                Type = ToastType.Warning,
                DurationMs = 5000
            });
            return;
        }

        IsModelLoading = true;
        StatusText = "Connecting to cloud...";
        try
        {
            var loaded = await _transcriptionService.LoadModelAsync(profile, "", false);
            if (_disposed) return;
            IsModelLoaded = loaded;

            if (IsModelLoaded)
            {
                Log.Info($"Cloud model ready: {_transcriptionService.BackendInfo}");
                StatusText = "Ready";
                BackendInfo = _transcriptionService.BackendInfo ?? "";
                ModelProfileDisplay = profile.GetDisplayName();
                RequestShowToast?.Invoke(this, new ToastEventArgs
                {
                    Message = $"Cloud model ready: {profile.GetDisplayName()}",
                    Type = ToastType.Success,
                    DurationMs = 3000
                });
            }
            else
            {
                Log.Error($"Cloud model failed to load. Info: {_transcriptionService.BackendInfo}");
                StatusText = "Failed to connect cloud model";
                BackendInfo = _transcriptionService.BackendInfo ?? "";
                RequestShowToast?.Invoke(this, new ToastEventArgs
                {
                    Message = "Cloud model unavailable — check your API key",
                    Type = ToastType.Warning,
                    DurationMs = 4000
                });
            }
        }
        finally
        {
            IsModelLoading = false;
        }
    }

    [RelayCommand]
    public void ToggleListening() => _ = ToggleListeningAsync();

    internal async Task ToggleListeningAsync()
    {
        // The command hotkey arms the NEXT recording. Consume that arming here so a
        // refused start (still transcribing, model loading, no model) cannot leak
        // command mode into the next ordinary dictation.
        var commandRequested = _pendingCommandMode;
        _pendingCommandMode = false;

        Log.Info($"ToggleListening called. IsListening: {IsListening}, IsTranscribing: {IsTranscribing}, IsModelLoaded: {IsModelLoaded}, IsModelLoading: {IsModelLoading}");

        if (_startingRecording || IsTranscribing)
        {
            Log.Debug("Ignoring - already transcribing");
            return;
        }

        if (IsModelLoading)
        {
            Log.Debug("Ignoring - model is loading");
            StatusText = "Please wait - loading model...";
            return;
        }

        if (!IsListening && _audioCaptureService.IsRecording)
        {
            ShowWarning("Stop the microphone test in Settings before recording.");
            return;
        }

        if (!IsModelLoaded)
        {
            Log.Warning("Model not loaded - cannot start listening");
            StatusText = "Choose a model in Settings";
            RequestShowSettings?.Invoke(this, EventArgs.Empty);
            return;
        }

        if (IsListening)
        {
            Log.Info("Stopping listening and starting transcription");
            await StopListeningAndTranscribeAsync();
        }
        else
        {
            Log.Info(commandRequested ? "Starting listening (command mode)" : "Starting listening");
            _commandModeRecording = commandRequested;
            _startingRecording = true;
            try { await StartListeningAsync(); }
            finally { _startingRecording = false; }
        }
    }

    internal async Task HoldToTalkAsync(Func<bool> chordDown)
    {
        if (!_settingsService.Settings.HoldToTalkEnabled || _startingRecording || IsListening ||
            IsTranscribing || IsModelLoading || !IsModelLoaded || _audioCaptureService.IsRecording) return;
        await ToggleListeningAsync();
        if (!IsListening || _transcriptionCts == null) return;
        // A release belongs only to the take this press started. Esc, a toggle stop,
        // or a new recording must never let a stale release publish another take.
        var cycle = _transcriptionCts;
        var token = cycle.Token;
        try
        {
            while (IsListening && ReferenceEquals(cycle, _transcriptionCts) && !token.IsCancellationRequested)
            {
                if (!chordDown())
                {
                    await StopListeningAndTranscribeAsync();
                    return;
                }
                await Task.Delay(20, token);
            }
        }
        catch (OperationCanceledException) when (token.IsCancellationRequested) { }
    }

    /// <summary>
    /// The command hotkey (Alt+W). It records exactly like dictation; the only
    /// difference is where the transcript goes when it finishes. Pressing it while a
    /// recording is already running simply stops that recording, in whatever mode it
    /// started, because the mode belongs to the recording and not to the key.
    /// </summary>
    [RelayCommand]
    public void ToggleCommandListening()
    {
        if (!IsListening) _pendingCommandMode = true;
        ToggleListening();
    }

    /// <summary>
    /// Test seam: mark the recording currently running as a command. ToggleListening
    /// does this from the hotkey's arming; tests start the recorder directly.
    /// </summary>
    internal void MarkRecordingAsCommand() => _commandModeRecording = true;

    /// <summary>Test seam: whether the NEXT recording is armed as a command.</summary>
    internal bool IsCommandModeArmed => _pendingCommandMode;

    /// <summary>
    /// Cancels the current recording without transcribing.
    /// Called when user presses ESC during recording.
    /// </summary>
    [RelayCommand]
    public void CancelRecording()
    {
        if (!_canCancel || (!IsListening && !IsTranscribing))
        {
            Log.Debug("CancelRecording called but not active");
            return;
        }

        SetCancellationAvailable(false);
        Log.Info(">>> CANCELLED (ESC) <<<");

        try
        {
            _earlyTranscription?.Dispose();
            _earlyTranscription = null;
            StopLivePreview();

            // Cancel the token — aborts in-flight Whisper decode if transcribing
            try { _transcriptionCts?.Cancel(); }
            catch (ObjectDisposedException) { /* already completed */ }

            // A fidelity check runs after delivery on its own token; ESC stops that too.
            _promptFidelityService?.CancelPending();

            // Stop recording without getting audio (no-op if already stopped)
            bool wasRecording = IsListening;
            if (wasRecording)
            {
                _audioCaptureService.StopRecording();
            }
            IsListening = false;

            // Restore volume if ducked
            if (wasRecording && _settingsService.Settings.DuckVolumeWhileRecording && _volumeDuckingService != null)
            {
                Log.Debug("Restoring volume after cancel");
                _ = _volumeDuckingService.RestoreAsync();
            }

            StatusText = "Cancelled";

            // Hide overlay
            RequestHideOverlay?.Invoke(this, EventArgs.Empty);

            // Reset status after short delay
            Task.Delay(Constants.StatusResetDelayMs).ContinueWith(_ =>
            {
                Application.Current.Dispatcher.Invoke(() =>
                {
                    if (!IsListening && !IsTranscribing)
                    {
                        StatusText = "Ready";
                    }
                });
            });
        }
        catch (Exception ex)
        {
            Log.Error("Failed to cancel recording", ex);
            IsListening = false;
            StatusText = "Ready";
        }
    }

    internal Task StartListeningAsync()
    {
        StopPlayback();
        _recordingCaptureDestination = _commandModeRecording ? null : _captureDestination;
        PromptMode = !_commandModeRecording && _settingsService.Settings.PromptingEnabled;
        bool volumeDucked = false;
        try
        {

            // Fresh cancellation source for this recording -> transcription cycle.
            // Disposed by the transcription path or CancelRecording.
            _transcriptionCts?.Dispose();
            _transcriptionCts = new CancellationTokenSource();

            // A concern about the previous prompt must not arrive over the next one.
            _promptFidelityService?.CancelPending();

            Log.Debug("Calling AudioCaptureService.StartRecording()");
            _audioCaptureService.StartRecording();
            IsListening = true;
            SetCancellationAvailable(true);

            // If the model was unloaded while idle, start reloading NOW so it overlaps with
            // the user speaking — by stop time it's usually ready and the reload costs no
            // perceived latency. TranscribeAsync awaits this same load if it's still going.
            _ = _transcriptionService.EnsureModelLoadedAsync();
            // Cloud models: open the connection and warm the audio encoder during speech too.
            _transcriptionService.PrewarmCloud();

            StatusText = "Listening...";
            Log.Info("Recording started - raising RequestShowOverlay");
            RequestShowOverlay?.Invoke(this, EventArgs.Empty);
            // Start the fade on this dispatcher, so an immediate Stop can cancel it.
            if (_settingsService.Settings.DuckVolumeWhileRecording && _volumeDuckingService != null)
            {
                volumeDucked = true;
                _ = _volumeDuckingService.DuckAsync();
            }
            StartLivePreview();
            StartEarlyTranscription();

            // Alt+W with no daemon used to end as pasted text. Start it now,
            // while he is talking, so it is listening by the time he stops.
            if (_commandModeRecording && _voiceCommandService?.IsDaemonLive == false)
            {
                _daemonLauncher.TryStart();
            }
        }
        catch (Exception ex)
        {
            Log.Error("Failed to start recording", ex);
            SetCancellationAvailable(false);
            _earlyTranscription?.Dispose();
            _earlyTranscription = null;
            StopLivePreview();
            if (IsListening) _audioCaptureService.StopRecording();
            IsListening = false;
            RequestHideOverlay?.Invoke(this, EventArgs.Empty);
            StatusText = $"Recording error: {ex.Message}";

            // Restore volume if we ducked it before the error
            if (volumeDucked && _volumeDuckingService != null)
            {
                Log.Debug("Restoring volume after recording start failure");
                _ = _volumeDuckingService.RestoreAsync();
            }
        }
        return Task.CompletedTask;
    }

    internal async Task StopListeningAndTranscribeAsync(RecoverableRecording? retry = null)
    {
        var deliveryClock = System.Diagnostics.Stopwatch.StartNew();
        var early = _earlyTranscription;
        _earlyTranscription = null;
        early?.StopScheduling();
        var cycle = _transcriptionCts;
        var cancellationToken = cycle?.Token ?? default;
        // The mode belongs to the recording that just ended. Read it once and clear it,
        // so a recovery replay of old audio is never treated as a command.
        var commandMode = _commandModeRecording && retry == null;
        var captureDestination = retry == null ? _recordingCaptureDestination : null;
        _commandModeRecording = false;
        RecoverableRecording? recovery = retry;
        try
        {
            // Signal the device before focus, clipboard, volume and UI work. Wait for
            // the outstanding audio callbacks below, without delaying the stop request.
            var flush = retry == null
                ? _audioCaptureService.StopRecordingAndFlushAsync(Constants.RecordingFlushTimeoutMs)
                : Task.FromResult(true);
            // Capture the foreground window NOW (at stop time) — this is the app
            // the user is currently looking at and wants to paste into.
            if (retry == null) _autoPasteService.CaptureTargetWindow();
            var commandTarget = commandMode ? _autoPasteService.CapturedWindow : null;

            // Snapshot the clipboard BEFORE anything (incl. the streamed first segment)
            // overwrites it, so it can be restored after a successful auto-paste.
            string? clipboardToRestore = null;
            if (_settingsService.Settings.AutoPaste && _settingsService.Settings.RestoreClipboardAfterPaste)
            {
                clipboardToRestore = _clipboardService.GetTextOrNull();
            }

            // Claim foreground privilege IMMEDIATELY on the UI thread.
            // Windows only grants SetForegroundWindow permission to the thread
            // that last received user input (our hotkey). If we wait until after
            // transcription (~1s later), the privilege expires and paste fails.
            if (retry == null) _autoPasteService.ClaimForegroundPrivilege();

            // Restore system volume if ducking is enabled (always try, service handles "not ducked" case)
            if (retry == null && _settingsService.Settings.DuckVolumeWhileRecording && _volumeDuckingService != null)
            {
                Log.Debug("Restoring volume after recording");
                _ = _volumeDuckingService.RestoreAsync(); // Fire-and-forget, don't block transcription
            }

            // No more previews once he has finished speaking: the real pass owns
            // the engine from here, and it must not queue behind a preview.
            StopLivePreview();

            IsListening = false;
            IsTranscribing = true;
            StatusText = "Transcribing...";
            if (retry != null) SetCancellationAvailable(true);

            // Stop recording AND wait for NAudio's in-flight buffers to be delivered.
            // Without this flush, the last 200-400ms of speech is lost — exactly "the last
            // part of what I said" in the user's transcript.
            Log.Debug("Calling AudioCaptureService.StopRecordingAndFlushAsync()");
            var flushed = await flush;
            cancellationToken.ThrowIfCancellationRequested();
            if (!flushed)
                ShowWarning("The microphone did not finish cleanly. The end of this recording may be missing.");

            Log.Debug("Getting recorded audio samples");
            var audioSamples = retry == null ? _audioCaptureService.GetRecordedAudioAsFloat()
                : await Task.Run(() => _recoveryStore.ReadSamples(retry), cancellationToken);
            cancellationToken.ThrowIfCancellationRequested();
            if (retry != null) PromptMode = retry.PromptMode;
            Log.Info($"Audio samples: {audioSamples.Length} ({audioSamples.Length / (float)Constants.SampleRate:F1}s at 16kHz)");

            if (audioSamples.Length == 0)
            {
                Log.Warning("No audio recorded!");
                StatusText = "No audio recorded";
                ShowWarning("No audio was recorded. Check your microphone in Settings.");
                IsTranscribing = false;
                RequestHideOverlay?.Invoke(this, EventArgs.Empty);
                return;
            }

            // Skip digital silence from muted/disconnected devices without risking quiet speech.
            if (Array.TrueForAll(audioSamples, sample => sample == 0f))
            {
                StatusText = "No audio detected";
                ShowWarning("No audio was detected. Check that your microphone is not muted.");
                return;
            }

            // Only recognition uses the trimmed view. Retain the original for retry.
            var originalAudio = audioSamples;
            if (retry == null) audioSamples = TrimSilence(audioSamples);

            if (recovery == null && _settingsService.Settings.ModelProfile.IsCloud())
            {
                recovery = new RecoverableRecording
                {
                    Samples = originalAudio, PromptMode = PromptMode,
                    Language = _settingsService.Settings.AutoDetectLanguage ? "auto" : _settingsService.Settings.Language
                };
                // Keep an in-memory copy even if disk is full; do not send unprotected audio.
                RecoverableRecordings.Insert(0, recovery);
            }
            if (recovery is { MemoryOnly: false, Samples.Length: > 0 })
            {
                StatusText = "Saving audio...";
                await SaveRecoveryAsync(recovery);
                cancellationToken.ThrowIfCancellationRequested();
            }

            StatusText = !_settingsService.Settings.ModelProfile.IsCloud() && !_transcriptionService.IsModelLoaded
                ? "Loading model..." : "Transcribing...";
            Log.Info("Starting transcription...");
            var startTime = DateTime.Now;
            var language = recovery?.Language ?? (_settingsService.Settings.AutoDetectLanguage ? "auto" : _settingsService.Settings.Language);

            // Use the same bounded, saved vocabulary at startup and on each recording.
            var vocabularyPrompt = VocabularyPromptBuilder.Build(_settingsService.Settings);
            if (vocabularyPrompt != null)
            {
                Log.Debug($"Vocabulary prompt: {vocabularyPrompt.Length} chars");
            }
            // Cloud models that take keyword hints get the same saved words as a list.
            var vocabularyTerms = VocabularyPromptBuilder.BuildCloudTerms(_settingsService.Settings);

            // Load text replacements for post-processing (applied after Whisper output)
            var textReplacements = _settingsService.Settings.UseCustomVocabulary
                ? _settingsService.Settings.TextReplacements
                : null;

            // Streaming callback: copy first segment to clipboard immediately (before full transcription completes).
            // This lets clipboard-only users paste sooner. Auto-paste waits for full text.
            Action<string>? onFirstSegment = null;
            // Partial clipboard writes help manual paste only. In auto-paste/prompt mode
            // they overwrite the user's clipboard even when the operation is cancelled.
            CancellationToken recognitionToken = default;
            if (!commandMode && captureDestination == null && _settingsService.Settings.CopyToClipboard && !_settingsService.Settings.AutoPaste && !PromptMode)
            {
                onFirstSegment = (text) =>
                {
                    try
                    {
                        // Strip hallucinations first — otherwise "Thanks for watching" can
                        // hit the clipboard before the full-pass clean runs.
                        text = TextPostProcessor.StripHallucinations(text);

                        // Apply post-processing to streamed segment too — same treatment as the
                        // full pass, so an early paste doesn't differ from the final text.
                        if (textReplacements is { Count: > 0 })
                            text = TextPostProcessor.ApplyReplacements(text, textReplacements, _settingsService.Settings.ExactSpellingKeys);
                        text = TextPostProcessor.CleanupPunctuation(text);

                        if (string.IsNullOrWhiteSpace(text))
                        {
                            Log.Debug("First segment empty after cleanup — skipping clipboard");
                            return;
                        }

                        Application.Current.Dispatcher.Invoke(() =>
                        {
                            if (!recognitionToken.IsCancellationRequested && !cancellationToken.IsCancellationRequested)
                                _clipboardService.SetText(text);
                        });
                        Log.Info($"First segment → clipboard ({text.Length} chars)");
                    }
                    catch (Exception ex)
                    {
                        Log.Warning($"First segment clipboard copy failed: {ex.Message}");
                    }
                };
            }

            var budget = _settingsService.Settings.ModelProfile.IsCloud()
                ? TimeSpan.FromMilliseconds(2 * Constants.CloudTranscriptionTimeoutMs)
                : ITranscriptionService.DefaultTimeout;
            TranscriptionResult result;
            try
            {
                result = await RecognitionRun.RunAsync(async token =>
                {
                    recognitionToken = token;
                    var reused = retry == null && early != null
                        ? await early.CompleteAsync(audioSamples, token)
                        : null;
                    token.ThrowIfCancellationRequested();
                    return reused ?? await _transcriptionService.TranscribeAsync(audioSamples, language, token,
                        onFirstSegment, vocabularyPrompt, vocabularyTerms);
                }, budget, cancellationToken);
            }
            catch (Exception ex) when (!cancellationToken.IsCancellationRequested)
            {
                Log.Error($"Recognition failed ({ex.GetType().Name})");
                result = new TranscriptionResult { ErrorMessage = "The recognizer could not finish." };
            }
            cancellationToken.ThrowIfCancellationRequested();
            var elapsed = DateTime.Now - startTime;

            Log.Info($"Transcription completed in {elapsed.TotalSeconds:F1}s. Success: {result.Success}");

            if (result.Success && !string.IsNullOrWhiteSpace(result.Text))
            {
                var recognized = result.Text;
                result.Text = TextPostProcessor.StripHallucinations(result.Text);

                // Apply the user's spelling rules.
                if (textReplacements is { Count: > 0 })
                {
                    var original = result.Text;
                    var corrected = TextPostProcessor.ApplyReplacements(original, textReplacements, _settingsService.Settings.ExactSpellingKeys);
                    if (corrected != original)
                    {
                        result.Text = corrected;
                        Log.Info($"Spelling replacements applied ({original.Length} to {corrected.Length} chars)");
                    }
                }

                // Clean up punctuation: merge false sentence breaks, normalize spacing
                result.Text = TextPostProcessor.CleanupPunctuation(result.Text);
                if (string.IsNullOrWhiteSpace(result.Text))
                {
                    StatusText = "No speech detected";
                    if (recovery == null)
                    {
                        recovery = KeepLocalRetry(originalAudio, language);
                        recovery.Error = "No speech detected. Listen back or retry before closing Talkty.";
                    }
                    ShowWarning("No speech was detected. Check the recording in To retry.");
                    return;
                }

                Log.Info($"Transcribed text length: {result.Text.Length} chars");
                var originalRecognition = recognized == result.Text || recognized + "." == result.Text
                    ? null : recognized;
                bool unusuallyShort = audioSamples.Length >= 15 * Constants.SampleRate && result.Text.Length <= 15;
                if (unusuallyShort && retry == null && !commandMode)
                {
                    if (recovery == null)
                    {
                        recovery = KeepLocalRetry(originalAudio, language);
                        recovery.Error = "Very little text. Check the recording in To retry before closing Talkty.";
                        ShowWarning(recovery.Error);
                    }
                    else ShowWarning("Very little text for this recording. Check the transcription.");
                }

                // Command mode: this dictation is an instruction for the machine, not
                // text for the cursor. It goes to the local daemon and stops here —
                // Prompting must never rewrite an instruction, and the clipboard and
                // auto-paste must not fire. If nothing is listening we fall through to
                // ordinary dictation, so a sentence is never lost to a stopped daemon.
                if (commandMode)
                {
                    cancellationToken.ThrowIfCancellationRequested();
                    SetCancellationAvailable(false);
                    // His words go on the pill before the daemon has said
                    // anything, so the wait is visibly about his sentence.
                    ReportCommand(result.Text, CommandStage.Sending, "Sending…");
                    var dispatch = await DispatchCommandAsync(result.Text, cancellationToken, commandTarget);
                    if (dispatch.Outcome != VoiceCommandOutcome.NotReached)
                    {
                        await RecordHistoryAsync(result, recovery);
                        StatusText = dispatch.Message;

                        if (dispatch.IsWorking)
                        {
                            // Accepted, not finished. Keep the pill on it and
                            // replace this line when the goal actually ends.
                            ReportCommand(result.Text, CommandStage.Working, dispatch.Message);
                            FollowCommandGoal(dispatch.GoalId!, result.Text);
                            return;
                        }

                        var stage = dispatch.Outcome == VoiceCommandOutcome.Uncertain || !dispatch.Ok
                            ? CommandStage.Failed
                            : CommandStage.Succeeded;
                        ReportCommand(result.Text, stage, dispatch.Message);
                        return;
                    }

                    // Alt+W is how he uses this machine hands-free. Its words are
                    // an instruction, never text for the cursor, so a missing
                    // daemon is answered by starting one and asking again. The
                    // first attempt provably reached nothing, so asking again
                    // cannot act twice.
                    Log.Info("Command not delivered. Starting the daemon and retrying once.");
                    ReportCommand(result.Text, CommandStage.Sending, "Starting the voice daemon…");
                    var second = await RetryCommandOnceAsync(result.Text, cancellationToken, commandTarget);
                    if (second is not null)
                    {
                        await RecordHistoryAsync(result, recovery);
                        StatusText = second.Message;
                        if (second.IsWorking)
                        {
                            ReportCommand(result.Text, CommandStage.Working, second.Message);
                            FollowCommandGoal(second.GoalId!, result.Text);
                            return;
                        }
                        ReportCommand(result.Text, second.Ok ? CommandStage.Succeeded : CommandStage.Failed, second.Message);
                        return;
                    }

                    await RecordHistoryAsync(result, recovery);
                    StatusText = dispatch.Message;
                    ReportCommand(result.Text, CommandStage.Failed,
                        "No voice daemon, so nothing ran. Your words are in History.");
                    ShowWarning("The voice daemon is not running, so that command did not run. " +
                                "It was not typed anywhere; run `hermes voice ensure`.");
                    return;
                }

                // Prompt mode: expand the transcription into a structured coding-agent prompt
                // before it hits the clipboard/paste. Falls back to the raw text on any failure.
                // When a prompt IS generated, keep the original transcription so history shows both.
                string? rawTranscriptionForHistory = null;
                if (PromptMode)
                {
                    if (_promptRefinementService?.IsConfigured == true)
                    {
                        var rawTranscription = result.Text;

                        // Classify BEFORE spending a generation call. On a genuinely one-line ask
                        // this can skip refinement entirely, which makes the common case faster
                        // rather than slower. Every failure path returns today's behaviour.
                        var plan = await PlanRefinementAsync(rawTranscription, cancellationToken);
                        cancellationToken.ThrowIfCancellationRequested();

                        if (plan.Decision == PromptPlanDecision.SkipRefinement)
                        {
                            Log.Info($"Prompt planning: dictation is already a prompt " +
                                     $"(kind={plan.Kind}, complexity={plan.Complexity:F2}) — skipping refinement");
                            StatusText = "Ready to paste";
                        }

                        else
                        {
                            StatusText = "Refining prompt...";
                            var refined = await _promptRefinementService.RefineAsync(
                                result.Text, cancellationToken,
                                PromptClassifier.HintFor(plan), plan.WantsQualityModel);
                            // Refiners can return null on cancellation. Never treat that as
                            // permission to paste the raw transcript.
                            cancellationToken.ThrowIfCancellationRequested();
                            if (!string.IsNullOrWhiteSpace(refined))
                            {
                                Log.Info($"Prompt mode: expanded into agent prompt ({result.Text.Length} → {refined.Length} chars)");
                                result.Text = refined;
                                rawTranscriptionForHistory = rawTranscription;

                                // Fidelity check: did the rewrite keep every instruction, value and
                                // prohibition? Deliberately NOT awaited — it must never sit between the
                                // user and their clipboard. It owns its own deadline, budget and
                                // cancellation, and in Record only it shows nothing at all.
                                StartFidelityCheck(rawTranscription, refined);
                            }
                            else
                            {
                                Log.Warning("Prompt refinement returned nothing — using raw transcription");
                                // The user asked for a prompt and is silently getting raw dictation —
                                // say so (unless they cancelled via ESC, where silence is expected).
                                if (cancellationToken.IsCancellationRequested == false)
                                {
                                    RequestShowToast?.Invoke(this, new ToastEventArgs
                                    {
                                        Message = _promptRefinementService.LastError
                                                  ?? "Prompting failed — copied the raw transcription instead",
                                        Type = ToastType.Warning,
                                        DurationMs = 5000
                                    });
                                }
                            }
                        }
                    }
                    else
                    {
                        Log.Warning("Prompt mode on but no OpenRouter key — skipping refinement");
                        RequestShowToast?.Invoke(this, new ToastEventArgs
                        {
                            Message = "Add your OpenRouter API key in Settings to use Prompting",
                            Type = ToastType.Warning,
                            DurationMs = 4000
                        });
                    }
                }

                cancellationToken.ThrowIfCancellationRequested();
                SetCancellationAvailable(false);
                StatusText = "Saving to history...";
                if (captureDestination != null)
                {
                    StatusText = "Adding to ADE draft...";
                    try
                    {
                        if (_captureClient is null) throw new InvalidOperationException("ADE delivery is unavailable. Your words remain in History.");
                        var delivery = await _captureClient.StageAsync(CaptureClient.Text(captureDestination, result.Text), cancellationToken);
                        StatusText = delivery.Accepted ? "Added to ADE draft" : "Saved for ADE delivery";
                        if (!delivery.Accepted) ShowWarning(delivery.Message);
                    }
                    catch (OperationCanceledException) { throw; }
                    catch (Exception ex) { StatusText = "Saved to history; ADE delivery unavailable"; ShowWarning(ex.Message); }
                }
                else if (_settingsService.Settings.CopyToClipboard)
                {
                    // Update clipboard with full text (overwrites first-segment partial if multi-segment)
                    Log.Debug("Copying full text to clipboard");
                    bool clipboardSuccess = false;
                    Application.Current.Dispatcher.Invoke(() =>
                    {
                        cancellationToken.ThrowIfCancellationRequested();
                        clipboardSuccess = _clipboardService.SetText(result.Text);
                        if (clipboardSuccess) _autoPasteService.NoteClipboardWrite();
                        Log.Debug($"Clipboard copy result: {clipboardSuccess}");
                    });

                    StatusText = clipboardSuccess ? "Copied to clipboard" : "Saved to history; clipboard unavailable";
                    Log.Info($"Stop-to-clipboard: {deliveryClock.ElapsedMilliseconds}ms, earlyReuse={early?.Reused == true}, success={clipboardSuccess}");
                    if (!clipboardSuccess)
                        ShowWarning("Could not copy the text. Your transcription is saved in History.");

                    if (retry == null && _settingsService.Settings.AutoPaste && clipboardSuccess)
                    {
                        // Run paste on thread pool so Thread.Sleep calls don't block UI thread.
                        // Overlay stays visible during paste — hiding it would cause focus changes.
                        Log.Debug("Auto-pasting at cursor");
                        var textForClipboard = result.Text;
                        var clipboardReadyForPaste = true;
                        var pasteOutcome = await Task.Run(() =>
                        {
                            cancellationToken.ThrowIfCancellationRequested();
                            return _autoPasteService.PasteToTargetWindow(ensureClipboardText: () =>
                            {
                                // Re-set clipboard right before Ctrl+V — focus switching can
                                // cause some apps to clear or claim the clipboard.
                                Application.Current.Dispatcher.Invoke(() =>
                                {
                                    cancellationToken.ThrowIfCancellationRequested();
                                    clipboardReadyForPaste = _clipboardService.SetText(textForClipboard);
                                    if (clipboardReadyForPaste) _autoPasteService.NoteClipboardWrite();
                                    if (!clipboardReadyForPaste)
                                        throw new InvalidOperationException("Clipboard became unavailable before paste.");
                                });
                            }, cancellationToken);
                        });
                        cancellationToken.ThrowIfCancellationRequested();

                        Log.Info($"Stop-to-paste: {deliveryClock.ElapsedMilliseconds}ms, earlyReuse={early?.Reused == true}, outcome={pasteOutcome}");
                        if (!clipboardReadyForPaste)
                        {
                            StatusText = "Saved to history; clipboard unavailable";
                            ShowWarning("The clipboard became unavailable before paste. Your transcription is saved in History.");
                        }
                        else if (pasteOutcome != PasteOutcome.Pasted)
                        {
                            // The text is safe on the clipboard — say WHY it didn't land
                            // instead of leaving the user staring at an unchanged window.
                            var reason = pasteOutcome switch
                            {
                                PasteOutcome.ClipboardChanged =>
                                    "The clipboard changed. Copy your transcription from History.",
                                PasteOutcome.TargetElevated =>
                                    "That app runs as administrator, so Windows blocks auto-paste — press Ctrl+V to paste.",
                                PasteOutcome.NoTarget =>
                                    "The window to paste into is gone — text is on the clipboard (Ctrl+V).",
                                PasteOutcome.FocusRestoreFailed =>
                                    "Couldn't focus the target window — text is on the clipboard (Ctrl+V).",
                                _ =>
                                    "Auto-paste failed — text is on the clipboard (Ctrl+V).",
                            };
                            RequestShowToast?.Invoke(this, new ToastEventArgs
                            {
                                Message = reason,
                                Type = ToastType.Warning,
                                DurationMs = 5000
                            });
                        }
                        else if (clipboardToRestore != null)
                        {
                            // Give the target app a beat to consume WM_PASTE, then hand the
                            // user their original clipboard back.
                            await Task.Delay(Constants.ClipboardRestoreDelayMs);
                            Application.Current.Dispatcher.Invoke(() =>
                            {
                                // Only restore if the clipboard still holds OUR transcription.
                                // If the user (or a rapid follow-up dictation) already changed
                                // it, restoring would clobber the newer content.
                                if (_clipboardService.GetTextOrNull() == textForClipboard)
                                {
                                    _clipboardService.SetText(clipboardToRestore);
                                    Log.Info("Previous clipboard content restored after paste");
                                }
                                else
                                {
                                    Log.Debug("Clipboard changed since paste — skipping restore");
                                }
                            });
                        }
                    }
                }

                await RecordHistoryAsync(result, recovery, rawTranscriptionForHistory, originalRecognition,
                    keepAudio: unusuallyShort && recovery is { MemoryOnly: true });
                if (result.UsedFallback is { } fallback)
                    RequestShowToast?.Invoke(this, new ToastEventArgs
                    {
                        Message = $"Transcribed using backup: {fallback.GetDisplayName()}",
                        Type = ToastType.Success, DurationMs = 5000
                    });
            }
            else
            {
                // Surface cancellation distinctly from generic failures
                if (_transcriptionCts?.IsCancellationRequested == true)
                {
                    Log.Info("Transcription cancelled via ESC");
                    StatusText = "Cancelled";
                }
                else
                {
                    Log.Warning($"Transcription failed or returned no text after {deliveryClock.ElapsedMilliseconds}ms");
                    if (recovery == null)
                    {
                        recovery = KeepLocalRetry(originalAudio, language);
                    }
                    if (recovery.MemoryOnly)
                    {
                        recovery.Error = (result.ErrorMessage ?? "No speech detected.") + " Retry before closing Talkty.";
                    }
                    else
                    {
                        recovery.Error = result.ErrorMessage ?? "Transcription failed.";
                        await SaveRecoveryAsync(recovery);
                    }
                    StatusText = result.ErrorMessage ?? "Transcription failed";
                    // The app usually lives hidden in the tray — StatusText alone is invisible
                    // there. Toast so the user knows nothing reached the clipboard.
                    RequestShowToast?.Invoke(this, new ToastEventArgs
                    {
                        Message = (result.ErrorMessage ?? "Transcription failed") +
                            (recovery.MemoryOnly ? " Open Talkty’s To retry tab before closing the app." : " Recording saved. Open Talkty to retry."),
                        Type = ToastType.Warning,
                        DurationMs = 5000
                    });
                }
            }

            // Hide overlay AFTER auto-paste completes — hiding before paste causes focus loss
            SetCancellationAvailable(false);
            IsTranscribing = false;
            RequestHideOverlay?.Invoke(this, EventArgs.Empty);

            // Brief pause so user sees "Copied to clipboard" before resetting
            await Task.Delay(100);
            if (!IsListening && !IsTranscribing)
            {
                StatusText = RecoverableRecordings.Count > 0 ? "Recording available in To retry." : "Ready";
            }
        }
        catch (OperationCanceledException) when (cancellationToken.IsCancellationRequested)
        {
            Log.Info("Transcription cancelled; output discarded");
            if (recovery != null) recovery.Error = "Transcription cancelled. Recording kept for retry.";
            StatusText = "Cancelled";
        }
        catch (Exception ex)
        {
            Log.Error("StopListeningAndTranscribe failed", ex);
            if (recovery != null) recovery.Error = "Could not finish or save to disk. Retry before closing Talkty.";
            ShowWarning(recovery != null ? recovery.Error : "Transcription could not finish. Please try again.");
            StatusText = $"Error: {ex.Message}";
            IsTranscribing = false;
            RequestHideOverlay?.Invoke(this, EventArgs.Empty);

            // Ensure volume is restored even on error
            if (_settingsService.Settings.DuckVolumeWhileRecording && _volumeDuckingService != null)
            {
                Log.Debug("Restoring volume after transcription error");
                _ = _volumeDuckingService.RestoreAsync();
            }
        }
        finally
        {
            early?.Dispose();
            // Covers cancellation and every early return, including empty cleaned output.
            if (ReferenceEquals(_transcriptionCts, cycle))
            {
                SetCancellationAvailable(false);
                if (IsTranscribing)
                {
                    IsTranscribing = false;
                    RequestHideOverlay?.Invoke(this, EventArgs.Empty);
                }
                cycle?.Dispose();
                _transcriptionCts = null;
            }
        }
    }

    private void ShowWarning(string message) =>
        RequestShowToast?.Invoke(this, new ToastEventArgs
        {
            Message = message,
            Type = ToastType.Warning,
            DurationMs = 5000
        });

    /// <summary>
    /// Decides what to do with a dictation before the refinement model sees it. Returns today's
    /// behaviour unless planning is switched on AND the classifier answers confidently, so the
    /// worst case is one extra sub-second call that changes nothing.
    /// </summary>
    private async Task<PromptPlan> PlanRefinementAsync(string transcript, CancellationToken cancellationToken)
    {
        var mode = _settingsService.Settings.PromptPlanning;
        if (mode == PromptPlanning.Off || _promptClassifier?.IsConfigured != true)
            return PromptPlan.Default("planning_off");

        var plan = await _promptClassifier.ClassifyAsync(transcript, cancellationToken);

        // Hints mode gets the kind and the model choice but never loses a refinement: only Full
        // may hand back raw dictation instead of a generated prompt.
        if (mode != PromptPlanning.Full && plan.Decision == PromptPlanDecision.SkipRefinement)
            return plan with { Decision = PromptPlanDecision.Refine, Reason = "skip_not_enabled" };

        return plan;
    }

    /// <summary>
    /// Starts the optional prompt-fidelity check. Fire-and-forget by design: the prompt is already
    /// on its way to the clipboard, so the check adds zero latency to delivery and a failure of any
    /// kind leaves the established flow untouched.
    /// </summary>
    /// <summary>
    /// Hand one command to the local daemon. Never throws; the service turns every
    /// failure into an outcome the caller can act on.
    /// </summary>
    private readonly VoiceDaemonLauncher _daemonLauncher;
    private SpeculativeTranscriber? _earlyTranscription;

    private void StartEarlyTranscription()
    {
        _earlyTranscription?.Dispose();
        _earlyTranscription = null;
        // Command previews already own this engine; preserve their separate behavior.
        if (_commandModeRecording || !_settingsService.Settings.TranscribeDuringPauses ||
            !_transcriptionService.IsModelLoaded) return;
        var settings = _settingsService.Settings;
        var language = settings.AutoDetectLanguage ? "auto" : settings.Language;
        var vocabulary = VocabularyPromptBuilder.Build(settings);
        var terms = VocabularyPromptBuilder.BuildCloudTerms(settings);
        var early = new SpeculativeTranscriber(
            _audioCaptureService.GetRecordedAudioAsFloat,
            _audioCaptureService.GetRecordedAudioTail,
            (audio, token) => _transcriptionService.TranscribeEarlyAsync(audio, language, token, vocabulary, terms),
            settings.ModelProfile.IsCloud(), _transcriptionCts?.Token ?? default,
            paused: _audioCaptureService.HasQuietTail);
        _earlyTranscription = early;
        early.Start();
    }
    private CancellationTokenSource? _previewCts;
    private Task? _preview;

    /// <summary>
    /// Whether showing words during the recording is worth it: a local model
    /// only. A cloud model would mean paying for every second of speech twice.
    /// </summary>
    internal bool CanPreviewLive =>
        // Only Alt+W. Ordinary dictation is a person typing with their voice:
        // it must cost exactly what it always did, and the engine holds one
        // decode state, so a preview mid-recording delays the real pass.
        _commandModeRecording
        && _transcriptionService.IsModelLoaded
        && _transcriptionService.CurrentProfile is { } profile
        && !profile.IsCloud();

    private void StartLivePreview()
    {
        StopLivePreview();
        if (!CanPreviewLive) return;
        var cts = new CancellationTokenSource();
        _previewCts = cts;
        var transcriber = new LivePreviewTranscriber(
            () => _audioCaptureService.GetRecordedAudioAsFloat(),
            async (audio, token) =>
            {
                var result = await _transcriptionService.TranscribeAsync(audio, PreviewLanguage, token);
                return result.Success ? result.Text : null;
            },
            text => Application.Current?.Dispatcher.BeginInvoke(() => LivePreview?.Invoke(this, text)));
        // No dispatcher continuation is needed here. A hotkey must never wait for
        // a preview whose cancelled delay is trying to resume on that same dispatcher.
        _preview = Task.Run(() => transcriber.RunAsync(cts.Token));
    }

    private string PreviewLanguage =>
        _settingsService.Settings.AutoDetectLanguage ? "auto" : _settingsService.Settings.Language;

    /// <summary>
    /// Stop previews without blocking the dispatcher. The transcription service
    /// waits for cancellation to unwind before allowing another native decode.
    /// </summary>
    private void StopLivePreview()
    {
        var cts = _previewCts;
        var running = _preview;
        _previewCts = null;
        _preview = null;
        if (cts is null) return;
        try { cts.Cancel(); } catch (ObjectDisposedException) { }
        // TranscriptionService serializes decoder access, including the final pass.
        // Let cancellation unwind off-thread while the microphone flushes.
        _ = (running ?? Task.CompletedTask).ContinueWith(_ => cts.Dispose(), TaskScheduler.Default);
    }

    /// <summary>Tell the pill what this command is doing. Never throws into the pipeline.</summary>
    private void ReportCommand(string text, CommandStage stage, string? detail)
    {
        try
        {
            CommandProgress?.Invoke(this, new CommandProgressEventArgs
            {
                Text = text,
                Stage = stage,
                Detail = detail ?? string.Empty,
            });
        }
        catch (Exception ex)
        {
            Log.Warning($"Command progress could not be shown: {ex.Message}");
        }
    }

    /// <summary>
    /// Watch a goal the daemon is still working on and keep the pill honest
    /// about it. Deliberately detached from the recording cycle: the next Alt+W
    /// must not wait for a goal, and a goal must not end because he spoke again.
    /// </summary>
    private void FollowCommandGoal(string goalId, string spoken)
    {
        if (_voiceCommandService is null) return;
        var service = _voiceCommandService;
        _ = Task.Run(async () =>
        {
            var progress = new Progress<VoiceGoalUpdate>(update =>
            {
                if (!update.Finished)
                {
                    var step = update.Steps > 0 ? $"Working… {update.Steps} steps" : "Working…";
                    ReportCommand(spoken, CommandStage.Working, update.Detail ?? step);
                    return;
                }

                // A goal that stopped to ask him something has not failed. It
                // is waiting, and the pill must read as a question he can answer
                // by saying yes, not as red text about something that went wrong.
                if (update.NeedsAnswer)
                {
                    ReportCommand(spoken, CommandStage.Asking, update.Detail ?? "Waiting for your answer. Say yes, or cancel.");
                    return;
                }

                var detail = update.Detail ?? (update.Succeeded ? "Done." : $"Stopped: {update.Status}.");
                ReportCommand(spoken, update.Succeeded ? CommandStage.Succeeded : CommandStage.Failed, detail);
                if (!update.Succeeded)
                {
                    RequestShowToast?.Invoke(this, new ToastEventArgs
                    {
                        Message = detail,
                        Type = ToastType.Warning,
                        DurationMs = 6000,
                    });
                }
            });

            try { await service.FollowGoalAsync(goalId, progress, CancellationToken.None); }
            catch (Exception ex) { Log.Info($"Goal {goalId} follow ended: {ex.Message}"); }
        });
    }

    private async Task<VoiceCommandResult> DispatchCommandAsync(string text, CancellationToken cancellationToken, CapturedWindowInfo? targetWindow)
    {
        _commandOperationId = Guid.NewGuid().ToString("D");
        if (_voiceCommandService == null || !_voiceCommandService.IsConfigured)
        {
            return new VoiceCommandResult(VoiceCommandOutcome.NotReached,
                "Command mode is not configured");
        }

        StatusText = "Sending command...";
        return await _voiceCommandService.DispatchAsync(text, targetWindow?.ProcessName, cancellationToken, targetWindow, _commandOperationId);
    }

    /// <summary>
    /// Start the daemon, wait for it to announce itself, and ask once more.
    /// Returns null when there is still nothing listening. Safe by construction:
    /// it only runs after an outcome that means nothing was sent.
    /// </summary>
    private async Task<VoiceCommandResult?> RetryCommandOnceAsync(
        string text, CancellationToken cancellationToken, CapturedWindowInfo? targetWindow)
    {
        if (_voiceCommandService is null) return null;
        // NotReached means nothing was sent, so asking again cannot act twice.
        if (!_voiceCommandService.IsDaemonLive && !_daemonLauncher.TryStart()) return null;

        var deadline = DateTime.UtcNow.AddMilliseconds(Constants.VoiceDaemonStartWaitMs);
        while (!_voiceCommandService.IsDaemonLive && DateTime.UtcNow < deadline)
        {
            if (cancellationToken.IsCancellationRequested) return null;
            try { await Task.Delay(250, cancellationToken); }
            catch (OperationCanceledException) { return null; }
        }
        if (!_voiceCommandService.IsDaemonLive) return null;

        var result = await _voiceCommandService.DispatchAsync(text, targetWindow?.ProcessName, cancellationToken, targetWindow, _commandOperationId);
        return result.Outcome == VoiceCommandOutcome.NotReached ? null : result;
    }

    private void StartFidelityCheck(string transcript, string rewrite)
    {
        var service = _promptFidelityService;
        if (service == null || service.Mode == PromptFidelityMode.Off) return;

        _ = Task.Run(async () =>
        {
            try
            {
                await service.EvaluateAsync(transcript, rewrite);
            }
            catch (Exception ex)
            {
                Log.Warning($"Fidelity check threw: {ex.GetType().Name}: {ex.Message}");
            }
        });
    }

    /// <summary>
    /// Shows a fidelity concern. The text quoted back is the USER'S OWN dictation and the label is
    /// a fixed string chosen by code — the check reports what may be missing, it never claims the
    /// prompt is wrong and it never offers a replacement.
    /// </summary>
    private void OnFidelityConcernRaised(object? sender, FidelityConcernEventArgs e)
    {
        if (e.Concerns.Count == 0) return;

        var message = BuildConcernMessage(e.Concerns);

        var dispatcher = Application.Current?.Dispatcher;
        if (dispatcher == null) return;
        dispatcher.InvokeAsync(() => RequestShowToast?.Invoke(this, new ToastEventArgs
        {
            Message = message,
            Type = ToastType.Warning,
            DurationMs = 8000
        }));
    }

    /// <summary>
    /// Assembles the concern message, bounded so it survives delivery as a Windows tray balloon.
    /// That is the normal delivery path — Talkty is in the tray while you dictate into another app
    /// — and the shell truncates balloon text at 256 characters silently, so a message that reads
    /// fine in the in-app toast would arrive cut in half where it actually matters.
    /// </summary>
    internal static string BuildConcernMessage(IReadOnlyList<FidelityConcern> concerns)
    {
        var quoteBudget = concerns.Count <= 1
            ? Constants.FidelityQuoteCharsSingle
            : Constants.FidelityQuoteCharsShared;

        var lines = concerns.Select(c =>
            string.IsNullOrWhiteSpace(c.SourceText)
                ? c.Label
                : $"{c.Label}: “{Shorten(c.SourceText, quoteBudget)}”");

        var message = "Prompt check — " + string.Join("  •  ", lines);

        // Belt as well as braces: the per-concern budget makes this rare, but the ceiling is what
        // actually guarantees nothing is silently cut by the shell.
        return message.Length <= Constants.FidelityToastMaxChars
            ? message
            : message[..(Constants.FidelityToastMaxChars - 1)].TrimEnd() + "…";
    }

    /// <summary>
    /// Trims a quoted clause to fit, breaking on a word boundary. Cutting mid-word ("at the moment
    /// a…") reads like a bug in the quote rather than a deliberate shortening of the user's own
    /// sentence.
    /// </summary>
    private static string Shorten(string text, int max)
    {
        if (text.Length <= max) return text;

        var cut = text[..max];

        // Only back off to a word boundary when the cut actually splits a word. If the budget
        // happens to end exactly on one, dropping the last whole word would waste it.
        var splitsAWord = !char.IsWhiteSpace(text[max]) && !char.IsWhiteSpace(cut[^1]);
        if (splitsAWord)
        {
            var lastSpace = cut.LastIndexOf(' ');
            // And only if the boundary does not throw away most of the budget.
            if (lastSpace >= max * 2 / 3) cut = cut[..lastSpace];
        }

        return cut.TrimEnd(' ', ',', ';', ':', '.', '-') + "…";
    }

    internal bool RememberSpelling(TranscriptionHistoryItem item, string heard, string spelling)
    {
        heard = heard.Trim();
        spelling = spelling.Trim();
        if (heard.Length == 0 || spelling.Length == 0 || heard == spelling ||
            heard.Contains("=>") || heard.Contains("->") || heard.IndexOfAny(['\r', '\n']) >= 0 ||
            spelling.IndexOfAny(['\r', '\n']) >= 0) return false;
        int index = History.IndexOf(item);
        if (index < 0) return false;
        var rule = new Dictionary<string, string> { [heard] = spelling };
        string corrected = TextPostProcessor.ApplyReplacements(item.Transcription, rule, [heard]);
        if (corrected == item.Transcription) return false;

        var settings = _settingsService.Settings;
        var oldRules = settings.TextReplacements;
        var oldExact = settings.ExactSpellingKeys;
        bool previouslyEnabled = settings.UseCustomVocabulary;
        var rules = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var pair in oldRules ?? new Dictionary<string, string>(DefaultVocabulary.DefaultReplacements))
            rules[pair.Key] = pair.Value;
        rules[heard] = spelling;
        settings.TextReplacements = rules;
        settings.ExactSpellingKeys = oldExact.Append(heard).Distinct(StringComparer.OrdinalIgnoreCase).ToList();
        settings.UseCustomVocabulary = true;
        if (!_settingsService.TrySave())
        {
            settings.TextReplacements = oldRules;
            settings.ExactSpellingKeys = oldExact;
            settings.UseCustomVocabulary = previouslyEnabled;
            return false;
        }
        History[index] = new TranscriptionHistoryItem
        {
            Text = item.IsPrompt ? item.Text : corrected,
            RawTranscription = item.IsPrompt ? corrected : null,
            OriginalRecognition = item.OriginalRecognition ?? item.Transcription,
            Timestamp = item.Timestamp, Duration = item.Duration
        };
        QueueHistorySave();
        return true;
    }

    internal void StopPlayback()
    {
        _playback?.Cancel();
        if (_playingRecording != null) _playingRecording.IsPlaying = false;
        _playingRecording = null;
    }

    [RelayCommand(AllowConcurrentExecutions = true)]
    private async Task PlayRecordingAsync(RecoverableRecording? recording)
    {
        var wasPlaying = ReferenceEquals(recording, _playingRecording);
        StopPlayback();
        if (wasPlaying || recording == null || _startingRecording || IsListening || IsTranscribing) return;
        using var session = new CancellationTokenSource();
        _playback = session;
        _playingRecording = recording;
        recording.IsPlaying = true;
        try
        {
            var samples = await Task.Run(() => _recoveryStore.ReadSamples(recording), session.Token);
            await new RecordingPlayback(samples).PlayAsync(session.Token);
        }
        catch (OperationCanceledException) when (session.IsCancellationRequested) { }
        catch (Exception ex)
        {
            Log.Error("Recording playback failed", ex);
            if (!session.IsCancellationRequested) ShowWarning("Could not play this recording. Check your sound output.");
        }
        finally
        {
            if (ReferenceEquals(_playback, session))
            {
                _playback = null;
                _playingRecording = null;
                recording.IsPlaying = false;
            }
        }
    }

    [RelayCommand]
    private async Task RetryRecordingAsync(RecoverableRecording? recording)
    {
        if (recording == null || _startingRecording || IsListening || IsTranscribing || IsModelLoading) return;
        if (recording.MemoryOnly && (_settingsService.Settings.ModelProfile.IsCloud() ||
            _transcriptionService.CurrentProfile?.IsCloud() == true))
        {
            ShowWarning("Choose a local model to retry this private recording.");
            return;
        }
        _transcriptionCts?.Dispose();
        _transcriptionCts = new CancellationTokenSource();
        StopPlayback();
        await StopListeningAndTranscribeAsync(recording);
    }

    [RelayCommand]
    private void DiscardRecording(RecoverableRecording? recording)
    {
        if (recording == null || IsListening || IsTranscribing) return;
        try
        {
            if (ReferenceEquals(recording, _playingRecording)) StopPlayback();
            if (!recording.MemoryOnly) _recoveryStore.Delete(recording.Id);
            RecoverableRecordings.Remove(recording);
        }
        catch (Exception ex) { Log.Error("Could not discard recording", ex); ShowWarning("Could not remove the saved recording."); }
    }

    /// <summary>
    /// Trims leading and trailing silence from audio samples.
    /// Uses RMS energy in 100ms windows with a 200ms safety margin on each end.
    /// Reduces audio Whisper must process — typically 10-25% faster inference.
    /// </summary>
    private static float[] TrimSilence(float[] samples) => AudioSilenceTrimmer.Trim(samples);

    private void OnAudioLevelChanged(object? sender, float level)
    {
        if (_disposed || !IsListening) return;
        Volatile.Write(ref _latestAudioLevel, float.IsFinite(level) ? Math.Clamp(level, 0, 1) : 0);
        // A busy UI needs the newest meter reading, not a backlog of audio callbacks.
        if (Interlocked.Exchange(ref _audioUpdatePending, 1) != 0) return;
        Application.Current.Dispatcher.InvokeAsync(() =>
        {
            Interlocked.Exchange(ref _audioUpdatePending, 0);
            if (!_disposed) AudioLevel = IsListening ? Volatile.Read(ref _latestAudioLevel) : 0;
        }, System.Windows.Threading.DispatcherPriority.Background);
    }

    partial void OnIsListeningChanged(bool value)
    {
        Volatile.Write(ref _latestAudioLevel, 0);
        AudioLevel = 0;
    }

    [RelayCommand]
    public void OpenSettings()
    {
        Log.Info("OpenSettings command");
        if (IsListening || IsTranscribing)
        {
            ShowWarning("Finish or cancel the current recording before opening Settings.");
            return;
        }
        RequestShowSettings?.Invoke(this, EventArgs.Empty);
    }

    [RelayCommand]
    public void DownloadUpdate()
    {
        if (string.IsNullOrEmpty(UpdateDownloadUrl))
        {
            Log.Warning("No update download URL available");
            return;
        }

        try
        {
            Log.Info($"Opening update download URL: {UpdateDownloadUrl}");
            System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo
            {
                FileName = UpdateDownloadUrl,
                UseShellExecute = true
            });
        }
        catch (Exception ex)
        {
            Log.Error("Failed to open update download URL", ex);
        }
    }

    [RelayCommand]
    public void DismissUpdate()
    {
        UpdateAvailable = false;
        Log.Info("Update notification dismissed");
    }

    [RelayCommand]
    public void CopyOriginal(TranscriptionHistoryItem? item)
    {
        if (item?.OriginalRecognition is { Length: > 0 } original)
            CopyHistoryItem(new TranscriptionHistoryItem { Text = original });
    }

    [RelayCommand]
    public void CopyHistoryItem(TranscriptionHistoryItem? item)
    {
        if (item != null)
        {
            Log.Debug("Copying history item");
            var copied = _clipboardService.SetText(item.Text);
            StatusText = copied ? "Copied to clipboard" : "Could not copy";
            if (!copied) ShowWarning("Could not copy the text. It is still available in History.");
            else RequestShowToast?.Invoke(this, new ToastEventArgs
            {
                Message = item.IsPrompt ? "Copied prompt to clipboard" : "Copied to clipboard",
                Type = ToastType.Success,
                DurationMs = 2000
            });
        }
    }

    [RelayCommand]
    public void CopyHistoryTranscription(TranscriptionHistoryItem? item)
    {
        if (item != null)
        {
            Log.Debug("Copying history transcription");
            var copied = _clipboardService.SetText(item.Transcription);
            StatusText = copied ? "Copied transcription" : "Could not copy";
            if (!copied) ShowWarning("Could not copy the text. It is still available in History.");
            else RequestShowToast?.Invoke(this, new ToastEventArgs
            {
                Message = "Copied transcription",
                Type = ToastType.Success,
                DurationMs = 2000
            });
        }
    }

    [RelayCommand]
    public void DeleteHistoryItem(TranscriptionHistoryItem? item)
    {
        if (item == null) return;
        History.Remove(item);
        if (History.Count == 0) HistorySearch = "";
        QueueHistorySave();
        Log.Info("History entry deleted");
    }

    [RelayCommand]
    public void ClearHistory()
    {
        HistorySearch = "";
        if (History.Count == 0) return;
        var count = History.Count;
        History.Clear();
        QueueHistorySave();
        Log.Info($"History cleared ({count} entries)");
        StatusText = "History cleared";
    }

    public void ApplySettings(AppSettings settings)
    {
        _earlyTranscription?.Dispose();
        _earlyTranscription = null;
        Log.Info($"ApplySettings: Profile={settings.ModelProfile}, Mic={settings.SelectedMicrophoneId}, UseGpu={settings.UseGpu}, Hotkey={settings.HotkeyModifier}+{settings.HotkeyKey}");

        // Capture current settings to detect changes
        var previousProfile = _settingsService.Settings.ModelProfile;
        var previousUseGpu = _settingsService.Settings.UseGpu;

        // Update settings
        _settingsService.Settings.ModelProfile = settings.ModelProfile;
        _settingsService.Settings.CloudFallbackModel = settings.CloudFallbackModel;
        _transcriptionService.SetCloudFallback(settings.CloudFallbackModel);
        _settingsService.Settings.SelectedMicrophoneId = settings.SelectedMicrophoneId;
        _settingsService.Settings.CopyToClipboard = settings.CopyToClipboard;
        _settingsService.Settings.TranscribeDuringPauses = settings.TranscribeDuringPauses;
        _settingsService.Settings.AutoPaste = settings.AutoPaste;
        _settingsService.Settings.RestoreClipboardAfterPaste = settings.RestoreClipboardAfterPaste;
        _settingsService.Settings.OverlayNearTextCursor = settings.OverlayNearTextCursor;
        _settingsService.Settings.Language = settings.Language;
        _settingsService.Settings.AutoDetectLanguage = settings.AutoDetectLanguage;
        _settingsService.Settings.UseGpu = settings.UseGpu;
        _settingsService.Settings.DuckVolumeWhileRecording = settings.DuckVolumeWhileRecording;
        _settingsService.Settings.VolumeDuckLevel = settings.VolumeDuckLevel;
        _settingsService.Settings.HotkeyModifier = settings.HotkeyModifier;

        // Apply volume duck level to the service
        if (_volumeDuckingService != null)
        {
            _volumeDuckingService.DuckLevel = settings.VolumeDuckLevel;
        }
        _settingsService.Settings.HotkeyKey = settings.HotkeyKey;
        _settingsService.Settings.HoldToTalkEnabled = settings.HoldToTalkEnabled;

        // Save vocabulary settings
        _settingsService.Settings.UseCustomVocabulary = settings.UseCustomVocabulary;
        _settingsService.Settings.CustomVocabulary = settings.CustomVocabulary;
        _settingsService.Settings.TextReplacements = settings.TextReplacements;
        _settingsService.Settings.ExactSpellingKeys = settings.ExactSpellingKeys.Where(key => settings.TextReplacements?.ContainsKey(key) == true).ToList();

        // Cloud API key (already encrypted by the settings dialog before it reaches here)
        _settingsService.Settings.OpenRouterApiKeyEncrypted = settings.OpenRouterApiKeyEncrypted;

        // Prompting model — persist the user's pick. Without this it was applied to the live refiner
        // (SetModel below) but never written to disk, so it reset to the default on every restart.
        _settingsService.Settings.PromptingModel = settings.PromptingModel;
        _settingsService.Settings.PromptingEnabled = settings.PromptingEnabled;

        // Same lesson: a new AppSettings field that is not copied here is applied to the live
        // services but never written to disk, so it resets on the next restart.
        _settingsService.Settings.PromptFidelity = settings.PromptFidelity;
        _settingsService.Settings.PromptPlanning = settings.PromptPlanning;
        _settingsService.Settings.CommandMode = settings.CommandMode;
        _settingsService.Settings.CommandHotkeyModifier = settings.CommandHotkeyModifier;
        _settingsService.Settings.CommandHotkeyKey = settings.CommandHotkeyKey;
        _settingsService.Settings.CommandEndpoint = settings.CommandEndpoint;
        _settingsService.Settings.CommandToken = settings.CommandToken;

        _settingsService.Settings.UnloadModelWhenIdle = settings.UnloadModelWhenIdle;
        _transcriptionService.SetIdleUnload(settings.UnloadModelWhenIdle);

        // Keep the engine's language hint in sync so idle-unload reloads build the
        // processor with the right language directly.
        _transcriptionService.SetLanguageHint(settings.AutoDetectLanguage ? "auto" : settings.Language);

        // Refresh the reload hint too; the live Whisper processor detects and applies
        // vocabulary changes on the next recording, without changing the selected model.
        _transcriptionService.SetVocabularyPrompt(VocabularyPromptBuilder.Build(settings));

        if (!_settingsService.TrySave())
            ShowWarning("Settings applied for this session only. Could not save them to disk.");
        OnPropertyChanged(nameof(CaptureDestinationLabel));
        OnPropertyChanged(nameof(CaptureDestinationHint));
        OnPropertyChanged(nameof(RecognitionModeLabel));

        _audioCaptureService.SelectDevice(settings.SelectedMicrophoneId);

        // Re-forward the (decrypted) cloud key so the live cloud engine + prompt refiner pick up changes.
        var updatedKey = ApiKeyProtector.Unprotect(settings.OpenRouterApiKeyEncrypted);
        _transcriptionService.SetCloudApiKey(updatedKey);
        _promptRefinementService?.SetApiKey(updatedKey);
        _promptRefinementService?.SetModel(settings.PromptingModel);
        if (_promptFidelityService != null)
        {
            _promptFidelityService.SetApiKey(updatedKey);
            _promptFidelityService.Mode = settings.PromptFidelity;
        }
        _promptClassifier?.SetApiKey(updatedKey);

        // Reload model if profile or GPU setting changed
        bool profileChanged = previousProfile != settings.ModelProfile;
        bool gpuChanged = previousUseGpu != settings.UseGpu;

        if (profileChanged || gpuChanged)
        {
            Log.Info($"Model reload required: ProfileChanged={profileChanged}, GpuChanged={gpuChanged}, UseGpu={settings.UseGpu}");
            _ = LoadModelAsync(settings.ModelProfile, settings.UseGpu);
        }
        else
        {
            // Update display name even if model didn't change
            ModelProfileDisplay = settings.ModelProfile.GetDisplayName();
        }
    }

    public void Dispose()
    {
        Dispose(true);
        GC.SuppressFinalize(this);
    }

    protected virtual void Dispose(bool disposing)
    {
        if (_disposed) return;

        if (disposing)
        {
            _disposed = true;
            StopPlayback();
            Log.Info("MainViewModel disposing...");

            _earlyTranscription?.Dispose();
            _earlyTranscription = null;
            try { _transcriptionCts?.Cancel(); } catch (ObjectDisposedException) { }
            StopLivePreview();
            _audioCaptureService.AudioLevelChanged -= OnAudioLevelChanged;

            if (_audioCaptureService is IDisposable audioDisposable)
            {
                Log.Debug("Disposing AudioCaptureService");
                audioDisposable.Dispose();
            }

            if (_transcriptionService is IDisposable transcriptionDisposable)
            {
                Log.Debug("Disposing TranscriptionService");
                transcriptionDisposable.Dispose();
            }

            if (_volumeDuckingService is IDisposable volumeDisposable)
            {
                Log.Debug("Disposing VolumeDuckingService");
                volumeDisposable.Dispose();
            }

            _transcriptionCts?.Dispose();

            // Workers only use immutable snapshots, so shutdown can finish disk writes
            // without waiting on the dispatcher or losing the last history action.
            _historySaveTask.GetAwaiter().GetResult();

            Log.Info("MainViewModel disposed");
        }

        _disposed = true;
    }
}

public class TranscriptionHistoryItem
{
    public string? OriginalRecognition { get; init; }
    public bool HasOriginalRecognition => !string.IsNullOrEmpty(OriginalRecognition);
    private string? _displayText;
    private string? _displayTranscription;

    /// <summary>Final output that was copied/pasted: the generated prompt when Prompting ran, else the transcription.</summary>
    public string Text { get; init; } = "";

    /// <summary>The original spoken transcription — set ONLY when Prompting expanded it into a prompt, so an
    /// entry carries both "what I said" and "the prompt the app generated". Null for plain transcriptions.</summary>
    public string? RawTranscription { get; init; }

    public DateTime Timestamp { get; init; }
    public TimeSpan Duration { get; init; }

    /// <summary>True when this entry was expanded by Prompting (it has both a transcription and a prompt).</summary>
    public bool IsPrompt => !string.IsNullOrWhiteSpace(RawTranscription);

    /// <summary>What the user actually said. For a prompted entry it's the raw field; otherwise Text already is it.</summary>
    public string Transcription => IsPrompt ? RawTranscription! : Text;

    // Let the available width control ellipsis. Fixed character limits waste space
    // in a resized window; line breaks should not expand a compact history card.
    public string DisplayText => _displayText ??= Text.ReplaceLineEndings(" ");
    public string DisplayTranscription => _displayTranscription ??= Transcription.ReplaceLineEndings(" ");

    public string Preview => Truncate(Text, 60);                       // final-output preview (prompt when prompted)
    public string TranscriptionPreview => Truncate(Transcription, 100); // "what I said"
    public string PromptPreview => Truncate(Text, 110);                // the generated prompt
    public string TimeDisplay => Timestamp.ToString("HH:mm:ss");

    private static string Truncate(string s, int max) => s.Length > max ? s[..(max - 3)] + "..." : s;
}
