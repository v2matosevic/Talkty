//! Single-channel RFC 7845 Opus stream. Final granule trims both padding and encoder delay.
use anyhow::{Result, ensure};
use std::{
    ffi::c_void,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
type Handle = *mut c_void;
struct Encoder(Handle, unsafe extern "C" fn(Handle));
impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe { (self.1)(self.0) }
    }
}
fn page(buf: &mut Vec<u8>, flags: u8, pos: u64, index: u32, packets: &[Vec<u8>]) {
    let off = buf.len();
    buf.extend(b"OggS\0");
    buf.push(flags);
    buf.extend(pos.to_le_bytes());
    buf.extend(0x544c4b32u32.to_le_bytes());
    buf.extend(index.to_le_bytes());
    buf.extend([0u8; 5]);
    for packet in packets {
        buf.extend(std::iter::repeat_n(255, packet.len() / 255));
        buf.push((packet.len() % 255) as u8)
    }
    buf[off + 26] = (buf.len() - off - 27) as u8;
    for p in packets {
        buf.extend(p)
    }
    let mut crc = 0u32;
    for &b in &buf[off..] {
        crc ^= (b as u32) << 24;
        for _ in 0..8 {
            crc = if crc >> 31 == 1 {
                crc << 1 ^ 0x04c11db7
            } else {
                crc << 1
            };
        }
    }
    buf[off + 22..off + 26].copy_from_slice(&crc.to_le_bytes())
}
pub fn encode(root: &Path, pcm: &[i16], cancel: &AtomicBool) -> Result<Vec<u8>> {
    ensure!(!pcm.is_empty(), "No speech captured");
    let lib = super::load(&root.join(if cfg!(windows) {
        "opus.dll"
    } else if cfg!(target_os = "macos") {
        "libopus.dylib"
    } else {
        "libopus.so"
    }))?;
    // SAFETY: opus.h ABI. 20 ms frames at 16 kHz. Handle is scoped to the library.
    unsafe {
        let create = lib.get::<unsafe extern "C" fn(i32, i32, i32, *mut i32) -> Handle>(
            b"opus_encoder_create",
        )?;
        let ctl = lib.get::<unsafe extern "C" fn(Handle, i32, ...) -> i32>(b"opus_encoder_ctl")?;
        let encode = lib
            .get::<unsafe extern "C" fn(Handle, *const i16, i32, *mut u8, i32) -> i32>(
                b"opus_encode",
            )?;
        let destroy = *lib.get(b"opus_encoder_destroy")?;
        let mut error = 0;
        let encoder = create(16000, 1, 2049, &mut error);
        ensure!(!encoder.is_null(), "Cannot open Opus encoder ({error})");
        let encoder = Encoder(encoder, destroy);
        let mut delay = 0i32;
        ensure!(
            ctl(encoder.0, 4002, 24000i32) == 0
                && ctl(encoder.0, 4010, 5i32) == 0
                && ctl(encoder.0, 4027, &mut delay as *mut i32) == 0
                && (0..16000).contains(&delay),
            "Cannot configure Opus"
        );
        let mut stream = Vec::with_capacity(pcm.len() / 4 + 512);
        let mut head = b"OpusHead\x01\x01".to_vec();
        head.extend((delay as u16 * 3).to_le_bytes());
        head.extend(16000u32.to_le_bytes());
        head.extend([0; 3]);
        page(&mut stream, 2, 0, 0, &[head]);
        page(
            &mut stream,
            0,
            0,
            1,
            &[b"OpusTags\x06\0\0\0Talkty\0\0\0\0".to_vec()],
        );
        let mut packets = Vec::new();
        let total = pcm.len() + delay as usize;
        let mut seq = 2;
        for offset in (0..total).step_by(320) {
            ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
            let mut frame = [0i16; 320];
            let input = &pcm[offset.min(pcm.len())..(offset + 320).min(pcm.len())];
            frame[..input.len()].copy_from_slice(input);
            let mut output = [0u8; 1275];
            let n = encode(encoder.0, frame.as_ptr(), 320, output.as_mut_ptr(), 1275);
            ensure!(n > 0, "Opus encoding failed ({n})");
            packets.push(output[..n as usize].to_vec());
            let last = offset + 320 >= total;
            if last || packets.len() == 32 {
                page(
                    &mut stream,
                    if last { 4 } else { 0 },
                    (offset + 320).min(total) as u64 * 3,
                    seq,
                    &packets,
                );
                seq += 1;
                packets.clear();
            }
        }
        Ok(stream)
    }
}
