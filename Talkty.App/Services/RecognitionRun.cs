using Talkty.App.Models;

namespace Talkty.App.Services;

/// <summary>One deadline for the caller, including model readiness and any
/// outstanding pause decode. The service keeps exclusive decoder ownership
/// until native processing has actually returned, even after this wait ends.</summary>
internal static class RecognitionRun
{
    internal static async Task<TranscriptionResult> RunAsync(
        Func<CancellationToken, Task<TranscriptionResult>> recognize,
        TimeSpan budget, CancellationToken cancellationToken)
    {
        cancellationToken.ThrowIfCancellationRequested();
        var lifetime = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        Task<TranscriptionResult>? work = null;
        try
        {
            lifetime.CancelAfter(budget);
            work = recognize(lifetime.Token);
            var result = await work.WaitAsync(lifetime.Token).ConfigureAwait(false);
            lifetime.Token.ThrowIfCancellationRequested();
            return result;
        }
        catch (OperationCanceledException) when (lifetime.IsCancellationRequested)
        {
            cancellationToken.ThrowIfCancellationRequested();
            return new TranscriptionResult
            {
                ErrorMessage = $"Recognition timed out after {budget.TotalSeconds:0.#} seconds."
            };
        }
        finally
        {
            if (work == null) lifetime.Dispose();
            else _ = work.ContinueWith(completed =>
            {
                // Observe a late fault without delivering a stale result or
                // disposing a token still in use by the decoder.
                if (completed.IsFaulted)
                    Log.Warning($"Recognition task failed ({completed.Exception!.GetBaseException().GetType().Name})");
                lifetime.Dispose();
            }, CancellationToken.None, TaskContinuationOptions.ExecuteSynchronously, TaskScheduler.Default);
        }
    }
}
