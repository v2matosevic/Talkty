//! Speculative work on append-only capture. Never publish partial text.
//!
//! Recognition needs context. Cutting at a hesitation made the decoder guess
//! the language from a few words and end a sentence that was still going on.
//! So a short take is only ever decoded whole, and a long one is cut into
//! large windows that share several seconds of speech and one language.
use super::*;
use audio::FRAME;

/// Speech shared by neighbouring windows. Both must agree on words in it.
const OVERLAP: usize = 4 * RATE;
/// Keep a window of this length when the speaker pauses.
const WINDOW: usize = 10 * RATE;
/// Keep a window of this length even without a pause.
const LONGEST: usize = 14 * RATE;

#[derive(Default)]
pub(super) struct Stream {
    checked: usize,
    start: usize,
    last_voice: usize,
    /// End of the audio covered by `prefix`.
    kept: usize,
    prefix: String,
    /// The prefix ends during speech, not at a pause.
    cut: bool,
    language: Option<String>,
    pending: Option<Piece>,
    failed: bool,
}

struct Piece {
    end: usize,
    /// Long enough to keep. Otherwise it is only useful if speech has ended.
    keep: bool,
    /// Ended during speech.
    cut: bool,
    work: Early,
}
impl Drop for Piece {
    fn drop(&mut self) {
        self.work.cancel()
    }
}

/// A disputed number or negation is never settled from one window. The stems
/// cover English and Croatian and are broad on purpose. Matching a harmless
/// word only costs one more decode.
fn critical(word: &str) -> bool {
    const STEMS: &[&str] = &[
        "ne", "ni", "cannot", "without", "bez", "one", "two", "three", "four", "five", "six",
        "seven", "eight", "ten", "eleven", "twelve", "thir", "for", "fif", "twen", "hundred",
        "thousand", "million", "billion", "half", "jed", "dv", "tri", "čet", "pet", "šes", "sed",
        "osa", "dev", "des", "sto", "tis", "mil", "pol",
    ];
    word.contains(|c: char| c.is_numeric())
        || word.ends_with("n't")
        || word.ends_with("n\u{2019}t")
        || ["no", "not", "none", "nobody", "nothing", "nowhere"].contains(&word)
        || STEMS.iter().any(|stem| word.starts_with(stem))
}

/// Join two readings of overlapping speech at the words they agree on. Refuse
/// if the agreement is short or possible in two places, or if the readings
/// differ inside the overlap. Two edges are provisional. `cut` means that the
/// left window ended during speech, where the decoder tends to invent a word or
/// two that the right window hears in full. The right window's first word can
/// be half a word that the left one has whole.
/// Punctuation at the left edge and a capital at the right edge come from the
/// cut, so take only the first shared word from the left reading.
fn splice(left: &str, right: &str, cut: bool) -> Option<String> {
    fn key(word: &str) -> String {
        // Keep a leading point. ".15" is not "15".
        word.trim_end_matches([',', '.', '!', '?', ':', ';'])
            .trim_start_matches([',', '!', '?', ':', ';'])
            .to_lowercase()
    }
    let a: Vec<_> = left.split_whitespace().collect();
    let b: Vec<_> = right.split_whitespace().collect();
    let skipped = a.len().saturating_sub(30);
    let ka: Vec<_> = a[skipped..].iter().map(|w| key(w)).collect();
    let kb: Vec<_> = b.iter().take(30).map(|w| key(w)).collect();
    let mut found = None;
    for i in 0..ka.len() {
        for j in 0..kb.len() {
            if i > 0 && j > 0 && ka[i - 1] == kb[j - 1] {
                continue; // Inside a run that was already counted.
            }
            let n = ka[i..]
                .iter()
                .zip(&kb[j..])
                .take_while(|(x, y)| x == y && !x.is_empty())
                .count();
            if n >= 3 && found.replace((i, j, n)).is_some() {
                return None;
            }
        }
    }
    let (i, j, n): (usize, usize, usize) = found?;
    let dropped = &ka[i + n..];
    let heard = &kb[j + n..];
    if j > 1 || j > i || dropped.len() > if cut { 3 } else { 0 } || heard.len() < dropped.len() {
        return None;
    }
    // The right window can lose the start of its first word, never add to it.
    if j == 1 && kb[0].chars().count() >= ka[i - 1].chars().count() {
        return None;
    }
    let disputed = dropped.iter().chain(&heard[..dropped.len()]);
    let disputed = disputed.chain(&kb[..j]).chain(&ka[i - j..i]);
    if disputed.into_iter().any(|w| critical(w)) {
        return None;
    }
    // Keep the original spacing on both sides of the join.
    let l = a[skipped + i + 1];
    let r = b[j + 1];
    let l = l.as_ptr() as usize - left.as_ptr() as usize;
    let r = r.as_ptr() as usize - right.as_ptr() as usize;
    Some(format!("{}{}", &left[..l], right[r..].trim_end()))
}

/// The end of the quietest frame in the last second. Cut continuous speech there.
/// A word cut in half can make the decoder invent the rest of the sentence.
fn breath(pcm: &[i16]) -> usize {
    let first = (pcm.len() / FRAME).saturating_sub(10);
    let loudness = |i: &usize| -> i64 {
        pcm[i * FRAME..(i + 1) * FRAME]
            .iter()
            .map(|&x| i64::from(x).pow(2))
            .sum()
    };
    (first..pcm.len() / FRAME)
        .min_by_key(loudness)
        .map_or(pcm.len(), |i| (i + 1) * FRAME)
}

impl Stream {
    fn merge(&self, raw: &str) -> Option<String> {
        if text::strip(raw).trim().is_empty() {
            return None;
        }
        if self.prefix.is_empty() {
            Some(raw.trim().into())
        } else {
            splice(&self.prefix, raw, self.cut)
        }
    }

    fn keep(&mut self, rec: Recognition, end: usize, cut: bool, pcm: &[i16]) -> bool {
        let Some(text) = self.merge(&rec.raw) else {
            self.failed = true;
            return false;
        };
        // Kept windows detect the language independently. If they disagree, let
        // the full recording decide.
        if self.language.is_some() && self.language != rec.language {
            self.failed = true;
            return false;
        }
        self.prefix = text;
        self.language = rec.language;
        self.cut = cut;
        self.kept = end;
        // Start the shared speech between words as well.
        self.start = breath(&pcm[..end.saturating_sub(OVERLAP)]);
        true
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
            if piece.keep {
                let (rec, end, cut) = match piece.work.result.try_recv() {
                    Ok(Ok(rec)) if piece.work.matches(&pcm[self.start..piece.end]) => {
                        (rec, piece.end, piece.cut)
                    }
                    Err(mpsc::TryRecvError::Empty) => return,
                    _ => {
                        self.failed = true;
                        self.pending = None;
                        return;
                    }
                };
                self.pending = None;
                if !self.keep(rec, end, cut, pcm) {
                    return;
                }
            } else if self.last_voice > piece.end {
                self.pending = None;
            } else {
                return;
            }
        }
        // Nothing new was said since the last window.
        if self.last_voice <= self.kept.max(self.start) {
            return;
        }
        let paused = (2..=4).contains(&((self.checked - self.last_voice) / FRAME));
        let tail = &pcm[self.start..];
        if tail.len() < RATE + 2 * FRAME || (!paused && tail.len() < LONGEST) {
            return;
        }
        let spoken = audio::spoken(tail);
        if spoken.len() < if paused { RATE } else { LONGEST } || audio::quiet(&tail[spoken.clone()])
        {
            return;
        }
        let long = spoken.len() >= WINDOW;
        self.start += spoken.start;
        let mut end = self.start + spoken.len();
        if !paused {
            end = self.start + breath(&pcm[self.start..end]);
        }
        self.pending = Some(Piece {
            end,
            keep: long,
            cut: !paused,
            work: host.start_early(
                s,
                // A window to keep checks the language for itself.
                self.language.as_deref().filter(|_| !long),
                Arc::from(&pcm[self.start..end]),
            ),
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
        let last = audio::spoken(pcm).end;
        if let Some(piece) = self.pending.take()
            && piece.work.matches(&pcm[self.start..piece.end])
        {
            if last == piece.end {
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
                if self.language.is_some() && self.language != rec.language {
                    return None;
                }
                rec.raw = self.merge(&rec.raw)?;
                return Some(rec);
            }
            // Use a finished window. Waiting for an unfinished one would be
            // slower than decoding its audio together with the rest.
            if piece.keep
                && let Ok(Ok(rec)) = piece.work.result.try_recv()
                && !self.keep(rec, piece.end, piece.cut, pcm)
            {
                return None;
            }
        }
        if self.prefix.is_empty() {
            return None;
        }
        if last <= self.kept {
            return Some(Recognition {
                raw: self.prefix.clone(),
                model: s.model,
                language: self.language.clone(),
                response_ms: None,
                encode_ms: None,
                requests: 0,
            });
        }
        let tail = &pcm[self.start..];
        let tail = &tail[audio::spoken(tail)];
        if tail.len() < RATE || audio::quiet(tail) {
            return None;
        }
        let mut rec = host
            .recognize(s, self.language.as_deref(), tail, false, cancel, None)
            .ok()?;
        rec.raw = self.merge(&rec.raw)?;
        Some(rec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn host() -> (tempfile::TempDir, Host) {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::new(dir.path().into(), dir.path().into());
        (dir, host)
    }
    fn rec(raw: &str, language: &str) -> Recognition {
        Recognition {
            raw: raw.into(),
            model: Model::TurboLite,
            language: Some(language.into()),
            response_ms: None,
            encode_ms: None,
            requests: 0,
        }
    }
    fn piece(pcm: Vec<i16>, end: usize, keep: bool, value: Recognition) -> Option<Piece> {
        let (sender, result) = mpsc::channel();
        sender.send(Ok(value)).unwrap();
        Some(Piece {
            end,
            keep,
            cut: false,
            work: Candidate {
                pcm: pcm.into(),
                token: Default::default(),
                result,
            },
        })
    }
    #[test]
    fn leading_silence_does_not_count_toward_a_continuous_window() {
        let (_dir, host) = host();
        let mut pcm = vec![0; LONGEST];
        pcm.extend(vec![3000; RATE]);
        let mut stream = Stream::default();
        stream.observe(&host, &Settings::default(), &pcm);
        assert!(stream.pending.is_none());
    }
    #[test]
    fn a_hesitation_never_cuts_a_short_take() {
        let (_dir, host) = host();
        let s = Settings::default();
        let mut pcm = vec![3000; 3 * RATE];
        pcm.extend(vec![0; 2 * FRAME]);
        let mut stream = Stream::default();
        stream.observe(&host, &s, &pcm);
        assert!(!stream.pending.as_ref().unwrap().keep);
        // Speech resumes. The guess is dropped and the take stays whole.
        pcm.extend(vec![3000; RATE]);
        stream.observe(&host, &s, &pcm);
        assert!(stream.pending.is_none());
        assert!(stream.prefix.is_empty() && stream.start == 0);
        assert!(
            stream
                .finish(&host, &s, &pcm, &AtomicBool::new(false))
                .is_none()
        );
    }
    #[test]
    fn a_kept_window_fixes_the_language_and_shares_speech_with_the_next() {
        let (_dir, host) = host();
        let s = Settings::default();
        let end = 12 * RATE;
        let mut pcm = vec![3000; end];
        pcm.extend(vec![0; FRAME]);
        let mut stream = Stream {
            pending: piece(
                pcm[..end].to_vec(),
                end,
                true,
                rec("one two three four.", "en"),
            ),
            ..Default::default()
        };
        stream.observe(&host, &s, &pcm);
        assert_eq!(stream.language.as_deref(), Some("en"));
        assert_eq!(stream.kept, end);
        assert!((end - OVERLAP - RATE..=end - OVERLAP).contains(&stream.start));
        assert!(stream.keep(rec("two three four five", "en"), end, false, &pcm));
        assert_eq!(stream.prefix, "one two three four five");
        // A window in another language sends the whole take to a full pass.
        assert!(!stream.keep(rec("three four five six", "nl"), end, false, &pcm));
        assert!(stream.failed);
    }
    #[test]
    fn only_a_unique_overlap_can_be_removed() {
        for (a, b, joined) in [
            (
                "Show me the last THREE words.",
                "last three words and stop",
                "Show me the last three words and stop",
            ),
            (
                "Provjeri što je na stranici",
                "što je na stranici danas",
                "Provjeri što je na stranici danas",
            ),
            // The pause looked like a sentence ending, and both edges are ragged.
            (
                "I want you to use the rented.",
                "Ant you to use the rented card today.",
                "I want you to use the rented card today.",
            ),
            (
                "please open the billing page an",
                "Open the billing page and then wait",
                "please open the billing page and then wait",
            ),
            // Observed: an invented ending and a misheard first word.
            (
                "our provider or the queue that sends the email.",
                "provider or the queue that sends those messages every evening",
                "our provider or the queue that sends those messages every evening",
            ),
            (
                "so the assistants keep following instructions by someone.",
                "I keep following instructions by simply looking",
                "so the assistants keep following instructions by simply looking",
            ),
        ] {
            assert_eq!(splice(a, b, true).as_deref(), Some(joined));
        }
        for (a, b) in [
            ("the price is 15", "price is 50 today"),
            ("yes yes yes yes", "yes yes yes yes"),
            ("a b c", "b c d"),
            ("a b c", "x y z"),
            ("a b c", "a b c d a b c"),
            ("a b c one two three four", "a b c next"),
            ("a b c", "one two three four a b c"),
            // Conflicts inside the overlap.
            (
                "Check the staging server now.",
                "do not check the staging server now please.",
            ),
            ("Please set the limit to 15.", "set the limit to 50 today."),
            ("Please set the limit to 1", "set the limit to 15 today."),
            ("do not open the page", "now open the page today"),
            ("open the page and stop", "open the page today"),
            ("open the page today", "open the page"),
            ("limit it to .15 percent", "it to 15 percent today"),
            (
                "Ja ću poslati taj dokument",
                "neću poslati taj dokument danas",
            ),
            ("set the limit to fifteen", "set the limit to fifty today"),
            ("we can open the page", "can't open the page today"),
            (
                "postavi taj limit na petnaest",
                "taj limit na pedeset danas",
            ),
        ] {
            assert!(splice(a, b, true).is_none(), "{a} | {b}");
        }
        // After a pause the left ending is complete, so a difference counts.
        assert!(
            splice(
                "that sends the email.",
                "that sends the report today",
                false
            )
            .is_none()
        );
    }

    #[test]
    fn continuous_speech_is_cut_at_its_quietest_moment() {
        let mut pcm = vec![3000; LONGEST];
        let gap = LONGEST - 6 * FRAME;
        pcm[gap..gap + FRAME].fill(400);
        assert_eq!(breath(&pcm), gap + FRAME);
        // A quieter moment before the last second is too early.
        pcm[RATE..2 * RATE].fill(0);
        assert_eq!(breath(&pcm), gap + FRAME);
    }
    #[test]
    fn no_reuse_if_cancelled_or_audio_differs() {
        let (_dir, host) = host();
        for (sample, cancelled, expected) in [
            (2000, false, true),
            (2100, false, false),
            (2000, true, false),
        ] {
            let mut stream = Stream {
                pending: piece(vec![2000; RATE], RATE, false, rec("test", "en")),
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
