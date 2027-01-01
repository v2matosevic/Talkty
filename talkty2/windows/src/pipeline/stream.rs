//! Speculative work on append-only capture. Never publish partial text.
use super::*;
use audio::FRAME;

#[derive(Default)]
pub(super) struct Stream {
    checked: usize,
    start: usize,
    last_voice: usize,
    overlap: bool,
    prefix: String,
    pending: Option<Piece>,
    failed: bool,
}

struct Piece {
    end: usize,
    continuous: bool,
    work: Early,
}

impl Piece {
    // Start guessing after 200 ms, but split only on a full 400 ms pause.
    fn stable(&self, pcm: &[i16]) -> bool {
        if self.continuous {
            return true;
        }
        // Short phrases need a longer break to distinguish a sentence
        // boundary from a hesitation. The piece already includes 200 ms.
        let extra = match self.work.pcm.len() {
            n if n >= 3 * RATE => 2 * FRAME,
            n if n >= 2 * RATE => 5 * FRAME,
            _ => return false,
        };
        pcm.get(self.end..self.end + extra)
            .is_some_and(|rest| rest.chunks_exact(FRAME).all(audio::quiet))
    }
}
impl Drop for Piece {
    fn drop(&mut self) {
        self.work.cancel()
    }
}

// Only remove an unambiguous repeated sequence. Preserve numbers, code,
// apostrophes and internal punctuation. Keep the second copy's ending.
fn splice(left: &str, right: &str) -> Option<String> {
    fn key(word: &str) -> String {
        word.trim_matches([',', '.', '!', '?', ':', ';'])
            .to_lowercase()
    }
    let a: Vec<_> = left.split_whitespace().rev().take(24).collect();
    let b: Vec<_> = right.split_whitespace().take(24).map(key).collect();
    let keys: Vec<_> = a.iter().rev().map(|w| key(w)).collect();
    let mut matches = (3..=a.len().min(b.len())).filter(|&n| keys.ends_with(&b[..n]));
    let n = matches.next()?;
    if matches.next().is_some()
        || b[..n].iter().any(String::is_empty)
        || keys.windows(n).filter(|w| *w == &b[..n]).count() != 1
        || b.windows(n).filter(|w| *w == &b[..n]).count() != 1
    {
        return None;
    }
    // Find the actual suffix boundary even if the first word occurs again.
    let boundary = a[n - 1];
    let offset = boundary.as_ptr() as usize - left.as_ptr() as usize;
    Some(format!("{}{}", &left[..offset], right.trim()))
}

impl Stream {
    fn merge(&self, raw: &str) -> Option<String> {
        if text::strip(raw).trim().is_empty() {
            return None;
        }
        if self.overlap {
            splice(&self.prefix, raw)
        } else if self.prefix.is_empty() {
            Some(raw.trim().into())
        } else {
            let prefix = if raw.trim().starts_with(char::is_uppercase)
                && self.prefix.ends_with(char::is_alphanumeric)
            {
                text::punctuate(&self.prefix)
            } else {
                self.prefix.clone()
            };
            Some(format!("{} {}", prefix, raw.trim()))
        }
    }

    pub(super) fn observe(&mut self, host: &Host, s: &Settings, pcm: &[i16]) {
        if self.failed || pcm.len() < self.checked + FRAME {
            return;
        }
        let previous = self.checked;
        self.checked = pcm.len() / FRAME * FRAME;
        // Anchor silence decisions to the same 100 ms frames as audio::spoken.
        // Inspect only new frames even during very long silent intervals.
        for (i, frame) in pcm[previous..self.checked].chunks_exact(FRAME).enumerate() {
            if !audio::quiet(frame) {
                self.last_voice = previous + (i + 1) * FRAME;
            }
        }
        let pcm = &pcm[..self.checked];
        if let Some(piece) = self.pending.as_ref() {
            if !piece.continuous && self.last_voice <= piece.end {
                return;
            }
            if !piece.stable(pcm) {
                self.pending = None;
            } else {
                let merged = match piece.work.result.try_recv() {
                    Ok(Ok(rec)) if piece.work.matches(&pcm[self.start..piece.end]) => {
                        self.merge(&rec.raw)
                    }
                    Err(mpsc::TryRecvError::Empty) => return,
                    _ => None,
                };
                let Some(raw) = merged else {
                    self.failed = true;
                    self.pending = None;
                    return;
                };
                self.prefix = raw;
                self.overlap = piece.continuous;
                self.start = piece.end - if self.overlap { 2 * RATE } else { 0 };
                self.pending = None;
            }
        }
        let tail = &pcm[self.start..];
        if self.last_voice <= self.start
            || self.checked - self.last_voice > 2 * FRAME
            || tail.len() < RATE + 2 * FRAME
        {
            return;
        }
        let paused = self.checked - self.last_voice == 2 * FRAME;
        if !paused && tail.len() < 12 * RATE {
            return;
        }
        let spoken = audio::spoken(tail);
        if spoken.len() < if paused { RATE } else { 12 * RATE }
            || audio::quiet(&tail[spoken.clone()])
        {
            return;
        }
        self.start += spoken.start;
        let end = self.start + spoken.len();
        self.pending = Some(Piece {
            end,
            continuous: !paused,
            work: host.start_early(s, Arc::from(&pcm[self.start..end])),
        });
    }

    pub(super) fn finish(
        &mut self,
        host: &Host,
        s: &Settings,
        pcm: &[i16],
        cancel: &AtomicBool,
    ) -> Option<Recognition> {
        if self.failed {
            return None;
        }
        if let Some(piece) = self.pending.take() {
            if !piece.work.matches(&pcm[self.start..piece.end]) {
                return None;
            }
            let done = audio::spoken(pcm).end == piece.end;
            if !done && (!piece.stable(pcm) || (!piece.continuous && pcm.len() - piece.end < RATE))
            {
                return None;
            }
            let wait = Instant::now();
            let mut rec = loop {
                if cancel.load(Ordering::Acquire) || wait.elapsed() >= Duration::from_secs(5) {
                    return None;
                }
                match piece.work.result.recv_timeout(Duration::from_millis(15)) {
                    Ok(Ok(rec)) => break rec,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    _ => return None,
                }
            };
            let merged = self.merge(&rec.raw)?;
            if done {
                rec.raw = merged;
                return Some(rec);
            }
            self.prefix = merged;
            self.overlap = piece.continuous;
            self.start = piece.end - if self.overlap { 2 * RATE } else { 0 };
        }
        if self.prefix.is_empty() {
            return None;
        }
        let tail = &pcm[self.start..];
        let tail = &tail[audio::spoken(tail)];
        if tail.len() < RATE || audio::quiet(tail) {
            return None;
        }
        let mut rec = host.recognize(s, tail, false, cancel, None).ok()?;
        rec.raw = self.merge(&rec.raw)?;
        Some(rec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leading_silence_does_not_count_toward_a_continuous_window() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::new(dir.path().into(), dir.path().into());
        let mut pcm = vec![0; 12 * RATE];
        pcm.extend(vec![3000; RATE]);
        let mut stream = Stream::default();
        stream.observe(&host, &Settings::default(), &pcm);
        assert!(stream.pending.is_none());
    }
    #[test]
    fn only_a_unique_overlap_can_be_removed() {
        assert_eq!(
            splice("Show me the last THREE words.", "last three words and stop").as_deref(),
            Some("Show me the last three words and stop")
        );
        assert_eq!(
            splice("Provjeri što je na stranici", "što je na stranici danas").as_deref(),
            Some("Provjeri što je na stranici danas")
        );
        for (a, b) in [
            ("the price is 15", "price is 50 today"),
            ("yes yes yes yes", "yes yes yes yes"),
            ("a b c", "b c d"),
            ("a b c", "x y z"),
            ("a b c", "a b c d a b c"),
        ] {
            assert!(splice(a, b).is_none());
        }
    }

    #[test]
    fn no_reuse_if_cancelled_or_audio_differs() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::new(dir.path().into(), dir.path().into());
        for (sample, cancelled, expected) in [
            (2000, false, true),
            (2100, false, false),
            (2000, true, false),
        ] {
            let (sender, result) = mpsc::channel();
            sender
                .send(Ok(Recognition {
                    raw: "test".into(),
                    model: Model::TurboLite,
                    response_ms: None,
                    encode_ms: None,
                    requests: 0,
                }))
                .unwrap();
            let mut stream = Stream {
                pending: Some(Piece {
                    end: RATE,
                    continuous: false,
                    work: Candidate {
                        pcm: vec![2000; RATE].into(),
                        token: Default::default(),
                        result,
                    },
                }),
                ..Default::default()
            };
            assert_eq!(
                stream
                    .finish(
                        &host,
                        &Settings::default(),
                        &vec![sample; RATE],
                        &AtomicBool::new(cancelled)
                    )
                    .is_some(),
                expected
            );
        }
    }

    #[test]
    fn scope_and_vocabulary() {
        let mut s = Settings {
            model: Model::TurboLite,
            language: "auto".into(),
            ..Default::default()
        };
        assert!(streaming(&s));
        for name in ["Talkty", "Hephaestus", "PostgreSQL", "SwiftUI", "Hetzner"] {
            assert!(decoder_prompt(&s).contains(name));
        }
        s.vocabulary = false;
        assert!(decoder_prompt(&s).is_empty());
        s.early = false;
        assert!(!streaming(&s));
        s.early = true;
        s.beam = true;
        assert!(!streaming(&s));
        s.beam = false;
        s.model = Model::Turbo;
        assert!(!streaming(&s));
    }
}
