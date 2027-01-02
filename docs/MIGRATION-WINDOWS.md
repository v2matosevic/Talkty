# Moving safely from Talkty 1 on Windows

**You can install Talkty 2 without uninstalling Talkty 1.** Quit the old app and turn off its sign-in startup. Keep the old profile until you have a verified backup and have confirmed the new setup works.

> **Data warning.** On a machine upgraded through several 1.x versions, the old uninstaller recorded **No** to removing user data and still removed the original profile directory. Do not rely on that prompt alone.

## Updating from Talkty 2.0.0

Resolve any recordings marked memory only in To retry before quitting. Run the 2.0.2 installer over the existing installation. Keep your models, settings and history. No import is needed.

## Before uninstalling anything

1. Save any memory-only retry you need. Disable launch at sign-in in Talkty 1 and quit from its tray menu.
2. Open File Explorer. Enter `%APPDATA%\Talkty` in the address bar. Copy the **entire folder** into a new private backup location outside both Talkty profiles and program directories. Include hidden files, settings, history, logs, models and saved recordings. Copy custom model directories separately.
3. Check that the copied files match. The PowerShell example below compares every file without printing its contents. Keep your backup private. Older logs and history can contain dictated text. Protected credentials and recordings may depend on the original Windows account.
4. Install Talkty 2 from the [official release](https://github.com/v2matosevic/Talkty/releases/tag/v2.0.0). Use **Settings → Setup and updates → Import Talkty 1** if needed, while the original profile still exists. Import can replace matching settings. The importer is not a full profile backup.
5. Check the recording shortcut, model, input device, History and **To retry**. To make the default model storage independent, copy the contents of the old `Models` folder into `%APPDATA%\Talkty2\Models` without overwriting existing files. Check each copy before removing the original. A custom model path can still refer to the old directory.
6. Only after these checks, decide whether to uninstall the old program. If you do, choose **No** to removing data and immediately verify the original folder again. Keep the independent backup even if the answer was **No**.

## Verify the copy

Use PowerShell 7. Set `$copy` to the actual copied folder. The original and copy should be separate directories. Do not use a backup inside the original directory.

```powershell
$ErrorActionPreference = 'Stop'
$original = (Resolve-Path -LiteralPath "$env:APPDATA\Talkty").Path
$copy = (Resolve-Path -LiteralPath (Read-Host 'Full path to your copy of the Talkty folder')).Path
if ($original -eq $copy -or $copy.StartsWith($original + '\', [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Use an independent copy outside the original profile.'
}
$files = @(Get-ChildItem -LiteralPath $original -Force -File -Recurse)
if (!$files.Count) { throw 'No source files found' }
foreach ($file in $files) {
    $relative = [IO.Path]::GetRelativePath($original, $file.FullName)
    $saved = Join-Path $copy $relative
    if (!(Test-Path -LiteralPath $saved -PathType Leaf) -or
        (Get-FileHash -LiteralPath $file.FullName).Hash -ne (Get-FileHash -LiteralPath $saved).Hash) {
        throw 'Missing or changed file. Keep the original and check your backup.'
    }
}
"Matched $($files.Count) files"
```

If the old profile disappears, restore the verified copy to `%APPDATA%\Talkty`. Do not overwrite any new data. The version 2 profile is a separate folder named `Talkty2`. You do not need to reinstall the legacy app to import the restored files.

## Why this matters

[Earlier installation scripts](https://github.com/v2matosevic/Talkty/blob/b1d05c9/installer/TalktySetup.iss) included an unconditional profile deletion. Inno Setup can [append to an existing uninstall log](https://jrsoftware.org/ishelp/topic_setup_uninstalllogmode.htm). A fresh-install keep-data test therefore does not cover every earlier upgrade chain. Talkty 2 uses a different application identity and never runs the old uninstaller.
