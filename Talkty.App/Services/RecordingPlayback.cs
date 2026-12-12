using NAudio.Wave;

namespace Talkty.App.Services;

internal sealed class RecordingPlayback(float[] samples) : ISampleProvider
{
    private int _position;
    public WaveFormat WaveFormat { get; } = WaveFormat.CreateIeeeFloatWaveFormat(Constants.SampleRate, 1);

    public int Read(float[] buffer, int offset, int count)
    {
        int length = Math.Min(count, samples.Length - _position);
        // NAudio can pass a WaveBuffer backed by a byte[] through its float[] view.
        Buffer.BlockCopy(samples, _position * sizeof(float), buffer, offset * sizeof(float), length * sizeof(float));
        _position += length;
        return length;
    }

    public async Task PlayAsync(CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        using var player = new WaveOutEvent();
        var finished = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        player.PlaybackStopped += (_, e) =>
        {
            if (e.Exception != null) finished.TrySetException(e.Exception);
            else finished.TrySetResult();
        };
        player.Init(this);
        player.Play();
        using var stop = token.Register(player.Stop);
        await finished.Task;
    }
}
