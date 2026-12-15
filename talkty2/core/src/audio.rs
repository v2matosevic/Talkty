use anyhow::{Result, bail, ensure};
use std::ops::Range;

pub const RATE: usize = 16000;
pub const FRAME: usize = RATE / 10;

pub fn quiet(samples: &[i16]) -> bool {
    !samples.is_empty()
        && samples.iter().map(|&x| i64::from(x).pow(2)).sum::<i64>() as f64
            <= (327.68_f64).powi(2) * samples.len() as f64
}
/// Sample windows are anchored to the beginning. Never trim away *all* quiet speech.
pub fn spoken(samples: &[i16]) -> Range<usize> {
    if samples.len() < 3 * FRAME {
        return 0..samples.len();
    }
    let mut parts = samples
        .chunks(FRAME)
        .enumerate()
        .filter(|(_, part)| !quiet(part));
    let Some((first, _)) = parts.next() else {
        return 0..samples.len();
    };
    let last = parts.next_back().map(|(i, _)| i).unwrap_or(first);
    first.saturating_sub(2) * FRAME..((last + 3) * FRAME).min(samples.len())
}
pub fn paused(pcm: &[i16], cloud: bool) -> bool {
    let n = if cloud { 8 } else { 4 } * FRAME;
    pcm.len() >= RATE + n && pcm[pcm.len() - n..].chunks(FRAME).all(quiet)
}
pub fn bytes(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|x| x.to_le_bytes()).collect()
}
pub fn pcm(data: &[u8]) -> Result<Vec<i16>> {
    ensure!(data.len().is_multiple_of(2), "Incomplete audio sample");
    Ok(data
        .chunks_exact(2)
        .map(|p| i16::from_le_bytes([p[0], p[1]]))
        .collect())
}
pub fn wave(samples: &[i16]) -> Vec<u8> {
    let n = (samples.len() * 2) as u32;
    let mut v = Vec::with_capacity(n as usize + 44);
    v.extend(b"RIFF");
    v.extend((36 + n).to_le_bytes());
    v.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    v.extend((RATE as u32).to_le_bytes());
    v.extend((RATE as u32 * 2).to_le_bytes());
    v.extend(b"\x02\0\x10\0data");
    v.extend(n.to_le_bytes());
    v.extend(samples.iter().flat_map(|x| x.to_le_bytes()));
    v
}
pub fn read_wave(data: &[u8]) -> Result<Vec<i16>> {
    ensure!(
        data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WAVE"),
        "Expected a WAVE file"
    );
    let mut v = &data[12..];
    let mut ok = false;
    while v.len() >= 8 {
        let n = u32::from_le_bytes(v[4..8].try_into()?) as usize;
        let part = v
            .get(8..8 + n)
            .ok_or_else(|| anyhow::anyhow!("Truncated WAVE file"))?;
        match &v[..4] {
            b"fmt " => {
                ok = part.len() >= 16
                    && part[..4] == [1, 0, 1, 0]
                    && part[4..8] == 16000u32.to_le_bytes()
                    && part[14..16] == [16, 0]
            }
            b"data" => {
                ensure!(ok && n > 0, "Use mono PCM16 at 16 kHz");
                return pcm(part);
            }
            _ => {}
        }
        v = v.get(8 + n + n % 2..).unwrap_or_default()
    }
    bail!("No audio in WAVE file")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_tail() {
        let mut p = vec![0; 4 * FRAME];
        p.extend([5000; RATE]);
        p.extend([0; 8 * FRAME]);
        assert!(paused(&p, true));
        let expected = p[spoken(&p)].to_vec();
        assert_eq!(expected.len(), RATE + FRAME * 4);
        p.extend([0; 477]);
        assert_eq!(p[spoken(&p)], expected);
        p.extend([32000; 15]);
        assert_ne!(p[spoken(&p)], expected);
        assert!(!paused(&p, true));
    }
    #[test]
    fn no_silent_loss() {
        let v = [25; RATE];
        assert_eq!(spoken(&v), 0..RATE);
        assert_eq!(read_wave(&wave(&v)).unwrap(), v);
        assert!(read_wave(&wave(&v)[..80]).is_err());
    }
}
