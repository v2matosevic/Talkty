using System.Windows;
using System.Windows.Controls;

namespace Talkty.App.Views;

public partial class SpellingWindow : Window
{
    private readonly Func<string, string, bool> _save;

    public SpellingWindow(string transcript, bool vocabularyEnabled, Func<string, string, bool> save)
    {
        InitializeComponent();
        _save = save;
        Transcript.Text = transcript;
        Hint.Text = vocabularyEnabled ? "Applies to this transcription and future dictation."
            : "Saving enables custom vocabulary and applies this spelling to this transcription and future dictation.";
    }

    private void Transcript_SelectionChanged(object sender, RoutedEventArgs e)
    {
        if (Heard != null && !string.IsNullOrWhiteSpace(Transcript.SelectedText))
            Heard.Text = Transcript.SelectedText.Trim();
    }

    private void Fields_Changed(object sender, TextChangedEventArgs e)
    {
        if (SaveRule != null) SaveRule.IsEnabled = Heard.Text.Trim().Length > 0 &&
            Spelling.Text.Trim().Length > 0 && Heard.Text.Trim() != Spelling.Text.Trim();
    }

    private void Save_Click(object sender, RoutedEventArgs e)
    {
        if (_save(Heard.Text, Spelling.Text)) DialogResult = true;
        else Hint.Text = "Could not save this rule. Select a whole word or phrase from the transcription and try again.";
    }
}
