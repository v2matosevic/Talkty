using System.Diagnostics;
using Talkty.App.Models;
using Talkty.App.Services;

namespace Talkty.App.ViewModels;

public partial class MainViewModel
{
    // Keep at most one failed local take. It never goes to the encrypted cloud
    // queue, and retrying it cannot silently switch engines to a cloud model.
    private RecoverableRecording KeepLocalRetry(float[] samples, string language)
    {
        var previous = RecoverableRecordings.FirstOrDefault(r => r.MemoryOnly);
        if (previous != null) RecoverableRecordings.Remove(previous);
        var retry = new RecoverableRecording
        {
            Samples = samples, SampleCount = samples.Length, Language = language,
            MemoryOnly = true, PromptMode = PromptMode
        };
        RecoverableRecordings.Insert(0, retry);
        return retry;
    }

    private async Task SaveRecoveryAsync(RecoverableRecording recording)
    {
        var clock = Stopwatch.StartNew();
        var timing = await Task.Run(() =>
        {
            var start = clock.ElapsedMilliseconds;
            _recoveryStore.Save(recording);
            return (start, end: clock.ElapsedMilliseconds);
        });
        Log.Info($"Recovery timing: queued={timing.start}ms, save={timing.end - timing.start}ms, resume={clock.ElapsedMilliseconds - timing.end}ms");
    }

    // Commands, capture and regular dictation must retire the matching audio
    // only after the history snapshot containing this result actually succeeds.
    private async Task RecordHistoryAsync(TranscriptionResult result, RecoverableRecording? recovery,
        string? rawTranscription = null, string? originalRecognition = null, bool keepAudio = false)
    {
        History.Insert(0, new TranscriptionHistoryItem
        {
            Text = result.Text, RawTranscription = rawTranscription, OriginalRecognition = originalRecognition,
            Timestamp = recovery?.Timestamp ?? result.Timestamp, Duration = result.Duration
        });
        if (History.Count > Constants.MaxHistoryEntries) History.RemoveAt(History.Count - 1);
        if (!await QueueHistorySave())
        {
            var message = "Text could not be saved to history.";
            if (recovery != null)
            {
                message += recovery.MemoryOnly ? " Retry before closing Talkty." : " Recording kept for retry.";
                recovery.Error = message;
            }
            ShowWarning(message);
            StatusText = "Could not save history";
            return;
        }
        if (StatusText == "Saving to history...") StatusText = "Saved to history";
        if (recovery == null || keepAudio) return;
        if (!recovery.MemoryOnly)
        {
            try { await Task.Run(() => _recoveryStore.Delete(recovery.Id)); }
            catch (Exception ex)
            {
                Log.Error("History saved but recovery cleanup failed", ex);
                recovery.Error = "Text saved to history. Could not remove this recording.";
                ShowWarning(recovery.Error);
                return;
            }
        }
        RecoverableRecordings.Remove(recovery);
    }
}
