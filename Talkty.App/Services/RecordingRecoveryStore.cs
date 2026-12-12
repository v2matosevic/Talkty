using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;
using System.Text.Json.Serialization;
using CommunityToolkit.Mvvm.ComponentModel;

namespace Talkty.App.Services;

public partial class RecoverableRecording : ObservableObject
{
    public Guid Id { get; set; } = Guid.NewGuid();
    public DateTime Timestamp { get; set; } = DateTime.Now;
    public float[] Samples { get; set; } = [];
    public int SampleCount { get; set; }
    public string Language { get; set; } = "en";
    public bool PromptMode { get; set; }
    [JsonIgnore] public bool MemoryOnly { get; init; }
    [ObservableProperty] private string _error = "Recording saved. Retry when ready.";
    [ObservableProperty] private bool _isPlaying;
    [JsonIgnore] public string Label => (SampleCount > 0 || Samples.Length > 0)
        ? $"{Timestamp:g} · {Math.Max(SampleCount, Samples.Length) / (double)Constants.SampleRate:F1}s" +
          (MemoryOnly ? " · In memory only" : "")
        : $"{Timestamp:g}";
    internal void RefreshLabel() => OnPropertyChanged(nameof(Label));
}

/// <summary>One atomic file per take. Metadata and audio are protected separately so
/// listing the queue needs only a small header. Original DPAPI/JSON takes open on demand.</summary>
public class RecordingRecoveryStore
{
    private static ReadOnlySpan<byte> Magic => "TLKR2"u8;
    private readonly string _directory;
    public RecordingRecoveryStore(string? directory = null) => _directory = directory ?? Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "Talkty", "Recovery");
    private string FilePath(Guid id) => Path.Combine(_directory, $"{id:N}.recording");

    private static FileStream OpenForReading(string path) => new(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);

    private sealed record Header(Guid Id, DateTime Timestamp, int SampleCount, string Language, bool PromptMode, string Error);

    public virtual void Save(RecoverableRecording recording)
    {
        if (recording.MemoryOnly) throw new InvalidOperationException("Local retry audio must stay in memory.");
        var path = FilePath(recording.Id);
        Directory.CreateDirectory(_directory);
        using (var stream = new FileStream(path + ".tmp", FileMode.Create, FileAccess.Write, FileShare.None))
        using (var writer = new BinaryWriter(stream))
        {
            if (recording.Samples.Length == 0)
            {
                // A failed retry changes only the error. Copy the protected audio as-is.
                using var reader = new BinaryReader(OpenForReading(path));
                if (ReadHeader(reader, recording.Id) is { } previous)
                {
                    WriteHeader(writer, previous with { Error = recording.Error });
                    reader.BaseStream.CopyTo(stream);
                }
                else
                {
                    string error = recording.Error;
                    var samples = ReadSamples(recording);
                    recording.Error = error;
                    WriteTake(writer, recording, samples);
                }
            }
            else WriteTake(writer, recording, recording.Samples);
            var flush = System.Diagnostics.Stopwatch.StartNew();
            stream.Flush(flushToDisk: true);
            Log.Info($"Recovery flush: {flush.ElapsedMilliseconds}ms");
        }
        var rename = System.Diagnostics.Stopwatch.StartNew();
        File.Move(path + ".tmp", path, overwrite: true);
        Log.Info($"Recovery rename: {rename.ElapsedMilliseconds}ms");
        if (recording.Samples.Length > 0) recording.SampleCount = recording.Samples.Length;
        recording.Samples = [];
    }

    private static void WriteHeader(BinaryWriter writer, Header header)
    {
        var encrypted = ProtectedData.Protect(JsonSerializer.SerializeToUtf8Bytes(header), null, DataProtectionScope.CurrentUser);
        writer.Write(Magic);
        writer.Write(encrypted.Length);
        writer.Write(encrypted);
    }

    private static void WriteTake(BinaryWriter writer, RecoverableRecording recording, float[] samples)
    {
        WriteHeader(writer, new Header(recording.Id, recording.Timestamp, samples.Length, recording.Language,
            recording.PromptMode, recording.Error));
        var clock = System.Diagnostics.Stopwatch.StartNew();
        var audio = ProtectedData.Protect(MemoryMarshal.AsBytes(samples.AsSpan()).ToArray(), null, DataProtectionScope.CurrentUser);
        var protect = clock.ElapsedMilliseconds;
        writer.Write(audio);
        Log.Info($"Recovery audio: protect={protect}ms, write={clock.ElapsedMilliseconds - protect}ms");
    }

    private static Header? ReadHeader(BinaryReader reader, Guid id)
    {
        if (!reader.ReadBytes(Magic.Length).AsSpan().SequenceEqual(Magic)) return null;
        int length = reader.ReadInt32();
        if (length <= 0 || length > 1024 * 1024 || length >= reader.BaseStream.Length - reader.BaseStream.Position)
            throw new InvalidDataException("Invalid recording header length.");
        var bytes = ProtectedData.Unprotect(reader.ReadBytes(length), null, DataProtectionScope.CurrentUser);
        var header = JsonSerializer.Deserialize<Header>(bytes);
        return header?.Id == id && header.SampleCount > 0 ? header : throw new InvalidDataException("Invalid recording header.");
    }

    public float[] ReadSamples(RecoverableRecording recording)
    {
        if (recording.Samples.Length > 0) return recording.Samples;
        using var reader = new BinaryReader(OpenForReading(FilePath(recording.Id)));
        if (ReadHeader(reader, recording.Id) is { } header)
        {
            var encrypted = reader.ReadBytes(checked((int)(reader.BaseStream.Length - reader.BaseStream.Position)));
            var bytes = ProtectedData.Unprotect(encrypted, null, DataProtectionScope.CurrentUser);
            if (bytes.LongLength != (long)header.SampleCount * sizeof(float)) throw new InvalidDataException("Incomplete recording.");
            return MemoryMarshal.Cast<byte, float>(bytes).ToArray();
        }
        reader.BaseStream.Position = 0;
        var legacy = JsonSerializer.Deserialize<RecoverableRecording>(ProtectedData.Unprotect(
            reader.ReadBytes(checked((int)reader.BaseStream.Length)), null, DataProtectionScope.CurrentUser));
        if (legacy?.Id != recording.Id || legacy.Samples.Length == 0) throw new InvalidDataException("Invalid saved recording.");
        recording.Timestamp = legacy.Timestamp;
        recording.SampleCount = legacy.Samples.Length;
        recording.PromptMode = legacy.PromptMode;
        recording.Language = legacy.Language;
        recording.Error = legacy.Error;
        recording.RefreshLabel();
        return legacy.Samples;
    }

    public virtual IReadOnlyList<RecoverableRecording> Load()
    {
        if (!Directory.Exists(_directory)) return [];
        var recordings = new List<RecoverableRecording>();
        foreach (var path in Directory.EnumerateFiles(_directory, "*.recording"))
        {
            try
            {
                if (!Guid.TryParseExact(Path.GetFileNameWithoutExtension(path), "N", out var id)) continue;
                using var reader = new BinaryReader(OpenForReading(path));
                var header = ReadHeader(reader, id);
                recordings.Add(header == null
                    ? new RecoverableRecording { Id = id, Timestamp = File.GetCreationTime(path), Error = "Saved by an earlier version of Talkty." }
                    : new RecoverableRecording { Id = id, Timestamp = header.Timestamp, SampleCount = header.SampleCount,
                        Language = header.Language, PromptMode = header.PromptMode, Error = header.Error });
            }
            catch (Exception ex) { Log.Error("Could not read a saved recording; file retained", ex); }
        }
        return recordings.OrderByDescending(r => r.Timestamp).ToList();
    }

    public virtual void Delete(Guid id) => File.Delete(FilePath(id));
}
