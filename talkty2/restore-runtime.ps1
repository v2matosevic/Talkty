#Requires -Version 7.2
[CmdletBinding()]
param(
 [Parameter(Mandatory)][string]$Destination,
 [string]$CacheRoot = $(if($env:NUGET_PACKAGES){$env:NUGET_PACKAGES}else{Join-Path $env:USERPROFILE '.nuget/packages'}),
 [switch]$Fresh
)
# Restore only packaged x64 binaries. Never execute package installation scripts.
$ErrorActionPreference='Stop'
$root=[IO.Path]::GetFullPath($Destination)
[void][IO.Directory]::CreateDirectory($root)
$packages=Get-Content -LiteralPath "$PSScriptRoot/native-runtime.json" -Raw | ConvertFrom-Json
foreach($package in $packages){
 $id=$package.package
 $version=$package.version
 if($id -notmatch '^[a-z0-9][a-z0-9.-]+$' -or $version -notmatch '^\d+\.\d+\.\d+$'){throw 'Invalid native dependency ID'}
 $relative="$id/$version/$id.$version.nupkg"
 $archive=Join-Path $CacheRoot $relative
 if($Fresh -or !(Test-Path -LiteralPath $archive)){
  $archive=Join-Path $root "packages/$id.$version.nupkg"
  if(!(Test-Path -LiteralPath $archive)){
   [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($archive))
   $part="$archive.$([guid]::NewGuid().ToString('N')).part"
   Write-Host "Restoring $id $version"
   Invoke-WebRequest "https://api.nuget.org/v3-flatcontainer/$relative" -OutFile $part -TimeoutSec 180
   if((Get-FileHash -LiteralPath $part).Hash -ne $package.sha256){throw "Unexpected archive for $id"}
   [IO.File]::Move($part,$archive)
  }
 }
 if((Get-FileHash -LiteralPath $archive).Hash -ne $package.sha256){throw "Unverified package $archive"}
 $zip=[IO.Compression.ZipFile]::OpenRead($archive)
 try{
  foreach($dll in $package.files){
   if($dll.path -notmatch '^(runtimes/(vulkan/)?win-x64/)?[a-zA-Z0-9_-]+\.dll$'){throw "Unexpected library path"}
   $dest=Join-Path $root $dll.path
   $member=$zip.GetEntry($dll.member)
   if(!$member){throw "Missing $($dll.member)"}
   if(!(Test-Path -LiteralPath $dest)){
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dest))
    [IO.Compression.ZipFileExtensions]::ExtractToFile($member,$dest,$false)
   }
   if((Get-FileHash -LiteralPath $dest).Hash -ne $dll.sha256){throw "Library mismatch for $dest"}
  }
 } finally { $zip.Dispose() }
}
Write-Host "Verified native runtime at $root"
