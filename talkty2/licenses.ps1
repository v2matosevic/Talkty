param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference='Stop'
$metadata = (& cargo metadata --format-version 1 --manifest-path "$PSScriptRoot/Cargo.toml" --locked --offline --filter-platform x86_64-pc-windows-msvc) | ConvertFrom-Json
if($LASTEXITCODE){throw 'Cargo metadata unavailable'}
$writer=[IO.StreamWriter]::new($Destination,$false,[Text.UTF8Encoding]::new($false))
try{
 $writer.WriteLine('Rust dependencies from Cargo.lock, including development and build dependencies.')
 $seen=@{}
 foreach($package in ($metadata.packages | Sort-Object name,version)){
  if(!$package.source){continue}
  $writer.WriteLine('========================================')
  $id="$($package.name) $($package.version)"
  $writer.WriteLine("$id   $($package.license)")
  $writer.WriteLine($package.repository)
  $dir=Split-Path -Parent $package.manifest_path
  foreach($file in (Get-ChildItem -LiteralPath $dir -File | Where-Object Name -Match '^(license|licence|copying|copyright|notice|authors)([-.].*)?$')){
   $hash=(Get-FileHash -LiteralPath $file.FullName).Hash
   if($seen.ContainsKey($hash)){
    $writer.WriteLine("$($file.Name) matches $($seen[$hash]) above.")
   }else{
    $seen[$hash]="$id $($file.Name)"
    $writer.WriteLine($file.Name)
    $writer.WriteLine([IO.File]::ReadAllText($file.FullName))
   }
  }
 }
}finally{$writer.Dispose()}
