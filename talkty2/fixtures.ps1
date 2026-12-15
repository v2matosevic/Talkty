# Synthesize two fixed test inputs locally. No microphone or network.
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Speech
$Root=Join-Path $PSScriptRoot 'evidence'
[void][IO.Directory]::CreateDirectory($Root)
$examples=@(
 'Keep the phone number optional. Do not publish the website until Friday. Check the mobile layout one more time.',
 'Open the project in Visual Studio Code. Use TypeScript and PostgreSQL. Change the timeout from fifteen seconds to fifty seconds.'
)
$format=[System.Speech.AudioFormat.SpeechAudioFormatInfo]::new(16000,[System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen,[System.Speech.AudioFormat.AudioChannel]::Mono)
for($i=0;$i -lt $examples.Count;$i++){
 $s=[System.Speech.Synthesis.SpeechSynthesizer]::new()
 try{
  $s.SelectVoice(@('Microsoft David Desktop','Microsoft Zira Desktop')[$i])
  $s.SetOutputToWaveFile((Join-Path $Root "voice$i.wav"),$format)
  $s.Speak($examples[$i])
 }finally{$s.Dispose()}
}
