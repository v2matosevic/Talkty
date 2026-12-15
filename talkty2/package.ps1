#Requires -Version 7.2
[CmdletBinding()]
param(
 [string]$RuntimeRoot,
 [switch]$BundleCuda,
 [switch]$Installer,
 [string]$TargetDir,
 [switch]$DebugBuild
)
$ErrorActionPreference='Stop'
$Configuration=if($DebugBuild){'debug'}else{'release'}
$Folder=if($DebugBuild){'Check'}elseif($BundleCuda){'Talkty2-CUDA'}else{'Talkty2'}
$Out=Join-Path $PSScriptRoot "dist/$Folder"
$Target=if ($TargetDir) {[IO.Path]::GetFullPath($TargetDir)} else {Join-Path $PSScriptRoot 'target'}
$version=(Get-Content -LiteralPath "$PSScriptRoot/../version.txt" -Raw).Trim()
if($version -notmatch '^\d+\.\d+\.\d+$'){throw 'Invalid Windows version'}
if(!(Select-String -LiteralPath "$PSScriptRoot/Cargo.toml" -SimpleMatch ('version = "'+$version+'"'))){throw 'Cargo and version.txt differ'}
if(!$RuntimeRoot){
 if($BundleCuda){throw 'Local CUDA bundles require -RuntimeRoot with the optional pack.'}
 $RuntimeRoot=Join-Path $Target 'native-win-x64'
 & "$PSScriptRoot/restore-runtime.ps1" -Destination $RuntimeRoot
}
$Root=(Resolve-Path -LiteralPath $RuntimeRoot).Path
$native=Get-Content -LiteralPath "$PSScriptRoot/native-runtime.json" -Raw|ConvertFrom-Json
foreach($package in $native){
 foreach($lib in $package.files){
  if((Get-FileHash -LiteralPath (Join-Path $Root $lib.path)).Hash -ne $lib.sha256){throw "Unverified native library $($lib.path)"}
 }
}
$Flags=@('build','--manifest-path',"$PSScriptRoot/Cargo.toml",'--locked','--target-dir',$Target,'--bin','talkty','-j','6')
if(!$DebugBuild){$Flags+='--release'}
& cargo @Flags
if($LASTEXITCODE){throw "Cargo build failed ($LASTEXITCODE)"}
$Files=@('opus.dll','sherpa-onnx-c-api.dll','onnxruntime.dll')
$Cpu=@('ggml-base-whisper.dll','ggml-cpu-whisper.dll','ggml-whisper.dll','whisper.dll')
$Paths=@('runtimes/win-x64','runtimes/vulkan/win-x64')
$Files+='runtimes/vulkan/win-x64/ggml-vulkan-whisper.dll'
if($BundleCuda){
 $Paths+='runtimes/cuda/win-x64'
 $Files+=@('cublas64_13.dll','cublasLt64_13.dll','cudart64_13.dll','runtimes/cuda/win-x64/ggml-cuda-whisper.dll')
}
foreach($Dir in $Paths){foreach($Dll in $Cpu){$Files+="$Dir/$Dll"}}
foreach($File in $Files){
 if(!(Test-Path -LiteralPath (Join-Path $Root $File) -PathType Leaf)){throw "Missing runtime dependency $File."}
}
foreach($File in $Files){
 $From=Join-Path $Root $File
 $To=Join-Path $Out $File
 [void][IO.Directory]::CreateDirectory((Split-Path -Parent $To))
 if(!(Test-Path -LiteralPath $To) -or ((Get-FileHash -LiteralPath $From).Hash -ne (Get-FileHash -LiteralPath $To).Hash)){
  Copy-Item -LiteralPath $From -Destination $To
 }
}
if((Get-Item -LiteralPath "$Target/$Configuration/talkty.exe").VersionInfo.ProductVersion -ne $version){throw 'Executable version mismatch'}
Copy-Item -LiteralPath "$Target/$Configuration/talkty.exe" -Destination "$Out/Talkty.exe"
$notices=@('sherpa-onnx-LICENSE.txt','onnxruntime-LICENSE.txt','onnxruntime-ThirdPartyNotices.txt','Opus-LICENSE.txt')
[void][IO.Directory]::CreateDirectory("$Out/notices")
foreach($notice in $notices){
 Copy-Item -LiteralPath "$PSScriptRoot/notices/$notice" -Destination "$Out/notices/$notice"
 $Files+="notices/$notice"
}
Copy-Item -LiteralPath "$PSScriptRoot/../LICENSE","$PSScriptRoot/../THIRD_PARTY_LICENSES" -Destination $Out
& "$PSScriptRoot/licenses.ps1" -Destination "$Out/licenses.txt"
if(Test-Path -LiteralPath "$PSScriptRoot/NOTICE.md"){Copy-Item -LiteralPath "$PSScriptRoot/NOTICE.md" -Destination $Out}
$Extra=Get-ChildItem -LiteralPath $Out -File -Recurse | Where-Object {
 [IO.Path]::GetRelativePath($Out,$_.FullName).Replace('\','/') -notin ($Files+@('Talkty.exe','LICENSE','THIRD_PARTY_LICENSES','NOTICE.md','licenses.txt'))
}
if($Extra){throw "Unrecognized files in staging directory. Build from a fresh workspace."}
$manifest=@(Get-ChildItem -LiteralPath $Out -File -Recurse|Sort-Object FullName|ForEach-Object {
 [PSCustomObject]@{path=[IO.Path]::GetRelativePath($Out,$_.FullName).Replace('\','/');bytes=$_.Length;sha256=(Get-FileHash -LiteralPath $_.FullName).Hash.ToLowerInvariant()}
})
$manifest|ConvertTo-Json -Depth 3|Set-Content -LiteralPath "$Out.payload.json" -Encoding utf8NoBOM
if($Installer){
 if($DebugBuild -or $BundleCuda){throw 'Only the standard release layout is packaged by the installer.'}
 $Compiler="${env:ProgramFiles(x86)}/Inno Setup 6/ISCC.exe"
 if(!(Test-Path -LiteralPath $Compiler)){throw 'Inno Setup 6 is required for -Installer.'}
 & $Compiler /Qp "$PSScriptRoot/installer.iss"
 if($LASTEXITCODE){throw "Inno Setup failed ($LASTEXITCODE)"}
 $name="TalktySetup-$version"
 $hash=(Get-FileHash -LiteralPath "$PSScriptRoot/dist/$name.exe").Hash.ToLowerInvariant()
 "$hash  $name.exe"|Set-Content -LiteralPath "$PSScriptRoot/dist/$name.sha256" -Encoding ascii
 Write-Host "Installer SHA-256 $hash"
}
Get-ChildItem -LiteralPath $Out -Recurse -File | Measure-Object -Property Length -Sum | Select-Object Count,Sum
Get-FileHash -LiteralPath "$Out/Talkty.exe"
