//! WASAPI shared mode. The device is opened only for an active take or explicit
//! mic test. The audio thread owns all COM objects and never waits on the UI.
use anyhow::{Context, Result, bail, ensure};
use std::{
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Foundation::HANDLE,
        Media::Audio::{Endpoints::IAudioEndpointVolume, *},
        System::Com::{
            StructuredStorage::{PropVariantClear, PropVariantToStringAlloc},
            *,
        },
    },
    core::{HSTRING, PWSTR},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_FAILED, WAIT_TIMEOUT},
    System::Threading::{
        AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
        WaitForSingleObject,
    },
};
struct Apartment;
impl Apartment {
    fn new() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
fn devices() -> Result<IMMDeviceEnumerator> {
    Ok(unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?)
}
unsafe fn take_string(s: PWSTR) -> Result<String> {
    unsafe {
        let text = s.to_string();
        CoTaskMemFree(Some(s.0.cast()));
        Ok(text?)
    }
}
pub fn microphones() -> Result<Vec<(String, String)>> {
    let _com = Apartment::new()?;
    // SAFETY: properties and endpoint IDs are allocated by COM, released here.
    unsafe {
        let list = devices()?.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
        let mut entries = Vec::new();
        for i in 0..list.GetCount()? {
            let device = list.Item(i)?;
            let id = take_string(device.GetId()?)?;
            let mut prop = device
                .OpenPropertyStore(STGM_READ)?
                .GetValue(&PKEY_Device_FriendlyName)?;
            let name = PropVariantToStringAlloc(&prop);
            PropVariantClear(&mut prop)?;
            entries.push((id, take_string(name?)?))
        }
        Ok(entries)
    }
}

struct Event(HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0.0);
        }
    }
}
struct Active(IAudioClient);
impl Drop for Active {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Stop();
        }
    }
}
// Scoped to the WASAPI reader. A machine with MMCSS disabled can still record.
struct AudioTask(windows_sys::Win32::Foundation::HANDLE);
impl AudioTask {
    fn join() -> Self {
        let mut index = 0;
        Self(unsafe { AvSetMmThreadCharacteristicsW(windows_sys::w!("Audio"), &mut index) })
    }
}
impl Drop for AudioTask {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                AvRevertMmThreadCharacteristics(self.0);
            }
        }
    }
}

pub struct Stream {
    active: Active,
    reader: IAudioCaptureClient,
    event: Event,
    _task: AudioTask,
    _com: Apartment,
}
impl Stream {
    pub fn start(id: &str) -> Result<Self> {
        let com = Apartment::new()?;
        // SAFETY: a shared, event-driven PCM stream. The device performs sample rate
        // conversion. All interfaces live until after Stop and on the creating thread.
        unsafe {
            let enumerator = devices()?;
            let device = if id.is_empty() {
                enumerator
                    .GetDefaultAudioEndpoint(eCapture, eConsole)
                    .context("No default microphone")?
            } else {
                enumerator
                    .GetDevice(&HSTRING::from(id))
                    .context("Selected microphone is unavailable")?
            };
            let audio: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = WAVEFORMATEX {
                wFormatTag: 1,
                nChannels: 1,
                nSamplesPerSec: 16000,
                nAvgBytesPerSec: 32000,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            // Request headroom for scheduling stalls, not a 100 ms read interval.
            // Wake on each shared-engine event and drain *all* available packets.
            const CAPACITY_100NS: i64 = 1_000_000;
            audio
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    flags,
                    CAPACITY_100NS,
                    0,
                    &format,
                    None,
                )
                .context("Microphone could not start shared PCM capture")?;
            let event = Event(HANDLE(CreateEventW(null(), 0, 0, null())));
            ensure!(!event.0.is_invalid(), "Cannot open microphone event");
            audio.SetEventHandle(event.0)?;
            let reader = audio.GetService()?;
            let task = AudioTask::join();
            audio
                .Start()
                .context("Cannot start microphone. Check microphone privacy settings.")?;
            Ok(Self {
                active: Active(audio),
                reader,
                event,
                _task: task,
                _com: com,
            })
        }
    }
    pub fn run(
        self,
        stop: &AtomicBool,
        mut sink: impl FnMut(&[i16]) -> Result<()>,
    ) -> Result<bool> {
        let mut last_data = Instant::now();
        let mut packet = Vec::with_capacity(1600);
        let mut discontinuity = false;
        let mut first = true;
        loop {
            // Stop on the next device event so speech in the last partial packet arrives.
            let status = unsafe { WaitForSingleObject(self.event.0.0, 40) };
            ensure!(status != WAIT_FAILED, "Microphone event failed");
            let done = stop.load(Ordering::Acquire);
            if done {
                unsafe { self.active.0.Stop()? }
            }
            // SAFETY: copy exactly one packet before release. WASAPI may deliver null
            // data for silent frames. No allocation, I/O or lock is held by the consumer
            // while the driver buffer is checked out.
            unsafe {
                while self.reader.GetNextPacketSize()? > 0 {
                    let (mut data, mut n, mut flags) = (null_mut(), 0, 0);
                    self.reader
                        .GetBuffer(&mut data, &mut n, &mut flags, None, None)?;
                    let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                    if data.is_null() && !silent {
                        self.reader.ReleaseBuffer(n)?;
                        bail!("Microphone returned no data")
                    }
                    packet.resize(n as usize, 0i16);
                    if silent {
                        packet.fill(0)
                    } else {
                        std::ptr::copy_nonoverlapping(
                            data,
                            packet.as_mut_ptr().cast(),
                            n as usize * 2,
                        )
                    }
                    self.reader.ReleaseBuffer(n)?;
                    if !first && flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0 {
                        discontinuity = true
                    }
                    first = false;
                    last_data = Instant::now();
                    sink(&packet)?;
                }
            }
            if done {
                return Ok(discontinuity);
            }
            if status == WAIT_TIMEOUT && last_data.elapsed() > Duration::from_secs(3) {
                bail!("Microphone stopped supplying audio")
            }
        }
    }
}

pub mod playback;

pub fn output_level() -> Result<f32> {
    let _com = Apartment::new()?;
    unsafe {
        let endpoint: IAudioEndpointVolume = devices()?
            .GetDefaultAudioEndpoint(eRender, eConsole)?
            .Activate(CLSCTX_ALL, None)?;
        Ok(endpoint.GetMasterVolumeLevelScalar()?)
    }
}
