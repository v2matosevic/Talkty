using System.Windows.Controls;
using Talkty.App.Models;
using Talkty.App.Services;
using Talkty.App.ViewModels;
using Xunit;

namespace Talkty.Tests;

public partial class TranscriptionFlowTests
{
    private sealed class PendingFade : IVolumeDuckingService
    {
        public Func<bool> Recording { get; set; } = () => false;
        public bool RecordingWhenDucked { get; private set; }
        public bool RecordingWhenRestored { get; private set; }
        public TaskCompletionSource Fade { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public bool IsDucked => false;
        public float DuckLevel { get; set; }
        public Task DuckAsync() { RecordingWhenDucked = Recording(); return Fade.Task; }
        public Task RestoreAsync() { RecordingWhenRestored = Recording(); Fade.TrySetResult(); return Task.CompletedTask; }
        public void Dispose() => Fade.TrySetResult();
    }

    [Fact]
    public Task CaptureDoesNotWaitForVolumeAndStopsBeforeRestore() => ui.Run(async () =>
    {
        var fade = new PendingFade();
        using var c = new Context(s => s.DuckVolumeWhileRecording = true, volume: fade);
        fade.Recording = () => c.Audio.IsRecording;
        var start = c.ViewModel.StartListeningAsync();
        Assert.True(c.Audio.IsRecording);
        Assert.True(fade.RecordingWhenDucked);
        Assert.False(fade.Fade.Task.IsCompleted);
        await start;
        await c.ViewModel.StopListeningAndTranscribeAsync();
        Assert.False(fade.RecordingWhenRestored);
        Assert.True(fade.Fade.Task.IsCompletedSuccessfully);
    });

    [Fact]
    public Task EscapeIsRegisteredThroughDecodeAndLateCompletionIsDiscarded() => ui.Run(async () =>
    {
        using var c = new Context(s => s.AutoPaste = false);
        var vm = c.ViewModel;
        int registrations = 0, releases = 0;
        vm.CancellationAvailable += (_, _) => registrations++;
        vm.CancellationEnded += (_, _) => releases++;
        var late = new TaskCompletionSource<TranscriptionResult>(TaskCreationOptions.RunContinuationsAsynchronously);
        var entered = new TaskCompletionSource<Action<string>?>(TaskCreationOptions.RunContinuationsAsynchronously);
        c.Engine.Run = (_, first) => { entered.SetResult(first); return late.Task; };
        await vm.StartListeningAsync();
        var processing = vm.StopListeningAndTranscribeAsync();
        Assert.Equal(1, registrations);
        Assert.Equal(0, releases);
        // Completing the pause worker can yield before the final decoder starts.
        // Exercise cancellation inside that decoder, regardless of scheduling.
        var send = await entered.Task.WaitAsync(TimeSpan.FromSeconds(3));
        Assert.NotNull(send);
        Assert.Equal(0, releases);
        vm.CancelRecording();
        vm.CancelRecording();
        await processing.WaitAsync(TimeSpan.FromSeconds(3));
        Assert.Equal(1, releases);
        Assert.False(vm.IsTranscribing);
        Assert.Empty(vm.RecoverableRecordings);
        c.Engine.Run = null;
        await c.Record();
        send("stale");
        late.SetResult(new TranscriptionResult { Success = true, Text = "stale" });
        Assert.Equal(2, releases);
        Assert.Equal("Build the feature.", Assert.Single(vm.History).Text);
        Assert.DoesNotContain("stale.", c.Clipboard.Writes);
    });

    [Fact]
    public Task LocalFailureKeepsOneUntrimmedPrivateTakeAndRetryDoesNotPaste() => ui.Run(async () =>
    {
        using var c = new Context();
        c.Engine.Run = (_, _) => Task.FromResult(new TranscriptionResult { ErrorMessage = "Timed out" });
        await c.Record();
        c.Audio.Samples = [.. new float[16000], .. Enumerable.Repeat(0.25f, 16000), .. new float[16000]];
        await c.Record();
        var item = Assert.Single(c.ViewModel.RecoverableRecordings);
        Assert.True(item.MemoryOnly);
        Assert.Equal(48000, item.Samples.Length);
        Assert.Empty(c.Recovery.Items);
        c.Settings.Settings.ModelProfile = ModelProfile.CloudMaiTranscribe2;
        await c.ViewModel.RetryRecordingCommand.ExecuteAsync(item);
        Assert.Equal(2, c.Engine.Calls);
        c.Settings.Settings.ModelProfile = ModelProfile.LargeTurbo;
        c.Engine.Run = null;
        await c.ViewModel.RetryRecordingCommand.ExecuteAsync(item);
        Assert.Single(c.ViewModel.History);
        Assert.Empty(c.ViewModel.RecoverableRecordings);
        Assert.Empty(c.Recovery.Items);
        Assert.Equal(0, c.Paste.Pasted);
    });

    [Fact]
    public Task SuccessfulCloudCommandRetiresRecordingAfterHistorySave() => ui.Run(async () =>
    {
        using var c = new Context(s => { s.ModelProfile = ModelProfile.CloudMaiTranscribe2; s.AutoPaste = false; });
        c.ViewModel.MarkRecordingAsCommand();
        await c.Record();
        Assert.Single(c.Voice.Sent);
        Assert.Empty(c.Clipboard.Writes);
        Assert.Single(c.ViewModel.History);
        Assert.Empty(c.Recovery.Items);
        Assert.Empty(c.ViewModel.RecoverableRecordings);
    });

    [Fact]
    public Task OriginalRecognitionStaysAccessibleAfterCleanup() => ui.Run(async () =>
    {
        using var c = new Context();
        c.Engine.Text = "Here is the plan. Thanks for watching.";
        await c.Record();
        var item = Assert.Single(c.ViewModel.History);
        Assert.False(item.IsPrompt);
        Assert.Equal("Here is the plan.", item.Text);
        Assert.Equal(c.Engine.Text, item.OriginalRecognition);
        var surface = LoadPreview("Talkty.App/MainWindow.xaml");
        surface.DataContext = c.ViewModel;
        Layout(surface, 680, 560);
        var copy = Assert.Single(Descendants<Button>(surface), b => Equals(b.Content, "Copy original"));
        Assert.Same(c.ViewModel.CopyOriginalCommand, copy.Command);
        copy.Command.Execute(copy.CommandParameter);
        Assert.Equal(c.Engine.Text, c.Clipboard.Text);
        SavePreview(surface, 680, 560, "original-recognition.png");
    });

    [Theory]
    [InlineData("cd ..")]
    [InlineData("Use ../src/app.ts")]
    [InlineData("git status")]
    [InlineData("https://example.test/a")]
    [InlineData("Use this closing line. Thanks for watching.")]
    [InlineData("Keep [music] in the subtitles.")]
    [InlineData("Please subscribe.")]
    [InlineData("Thanks for watching.")]
    public void LiteralAndStandaloneSpeechSurviveCleanup(string input) =>
        Assert.Equal(input, TextPostProcessor.CleanupPunctuation(TextPostProcessor.StripHallucinations(input)));

    [Fact]
    public Task UnexpectedDecoderFailureIsRetryableAndDoesNotPaste() => ui.Run(async () =>
    {
        using var c = new Context();
        c.Engine.Run = (_, _) => throw new InvalidOperationException("Decoder unavailable");
        await c.Record();
        Assert.True(Assert.Single(c.ViewModel.RecoverableRecordings).MemoryOnly);
        Assert.Empty(c.Clipboard.Writes);
        Assert.Equal(0, c.Paste.Pasted);
        Assert.False(c.ViewModel.IsTranscribing);
    });

    [Fact]
    public Task SuspiciousLocalResultDoesNotDestroyTheTake() => ui.Run(async () =>
    {
        using var c = new Context();
        c.Engine.Text = "Thank you.";
        c.Audio.Samples = Enumerable.Repeat(0.125f, 20 * 16000).ToArray();
        await c.Record();
        Assert.Equal("Thank you.", c.Clipboard.Text);
        Assert.Equal("Thank you.", Assert.Single(c.ViewModel.History).Text);
        var retry = Assert.Single(c.ViewModel.RecoverableRecordings);
        Assert.True(retry.MemoryOnly);
        Assert.Empty(c.Recovery.Items);
        Assert.Contains(c.Warnings, warning => warning.Contains("Very little text"));
        c.ViewModel.DiscardRecordingCommand.Execute(retry);
        Assert.Empty(c.ViewModel.RecoverableRecordings);
    });

    [Fact]
    public Task CloudCommandFailureToPersistHistoryKeepsProtectedTake() => ui.Run(async () =>
    {
        using var c = new Context(s => s.ModelProfile = ModelProfile.CloudMaiTranscribe2);
        c.Settings.OnSaveHistory = _ => throw new System.IO.IOException("No storage");
        c.ViewModel.MarkRecordingAsCommand();
        await c.Record();
        Assert.Single(c.Voice.Sent);
        Assert.Single(c.Recovery.Items);
        Assert.Single(c.ViewModel.RecoverableRecordings);
        Assert.Contains(c.Warnings, warning => warning.Contains("could not be saved to history"));
    });

    [Fact]
    public Task ModelChangeKeepsOnlyValidLanguageOptionsAndPreservesEmptyVocabulary() => ui.Run(() =>
    {
        using var c = new Context(s =>
        {
            s.ModelProfile = ModelProfile.LargeTurbo;
            s.Language = "hr";
            s.CustomVocabulary = [];
            s.TextReplacements = [];
        });
        using var settings = new SettingsViewModel(c.Settings, c.Audio);
        Assert.Equal("hr", settings.SelectedLanguage.Code);
        settings.SelectedProfile = ModelProfile.CloudMaiTranscribe2;
        Assert.DoesNotContain(settings.AvailableLanguages, language => language.Code == "hr");
        Assert.Equal("auto", settings.SelectedLanguage.Code);
        Assert.Empty(settings.CustomVocabularyText);
        Assert.Empty(settings.TextReplacementsText);
        bool saved = false;
        settings.SettingsSaved += (_, updated) =>
        {
            saved = true;
            Assert.Empty(updated.CustomVocabulary!);
            Assert.Empty(updated.TextReplacements!);
            Assert.Equal("auto", updated.Language);
        };
        settings.Save();
        Assert.True(saved);
        return Task.CompletedTask;
    });

    [Fact]
    public async Task RecognitionDeadlineReturnsWithoutWaitingForNativeCompletion()
    {
        var late = new TaskCompletionSource<TranscriptionResult>(TaskCreationOptions.RunContinuationsAsynchronously);
        CancellationToken worker = default;
        var result = await RecognitionRun.RunAsync(token => { worker = token; return late.Task; },
            TimeSpan.FromMilliseconds(50), CancellationToken.None).WaitAsync(TimeSpan.FromSeconds(3));
        Assert.False(result.Success);
        Assert.True(worker.IsCancellationRequested);
        Assert.Contains("timed out", result.ErrorMessage);
        late.SetResult(new TranscriptionResult { Success = true, Text = "too late" });
    }
}
