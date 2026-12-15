//! Passive spelling memory is derived from recent, encrypted take metadata.
//! Never observe another app's edits, invent a synonym, or send this list to a provider.
use crate::{CODING, Dictionary};
use regex::Regex;
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

static BUILT_INS: LazyLock<HashSet<String>> =
    LazyLock::new(|| CODING.terms.iter().map(|t| t.to_lowercase()).collect());
pub fn custom(term: &str) -> bool {
    !BUILT_INS.contains(&term.to_lowercase())
}

fn distinctive(s: &str) -> bool {
    s.chars().skip(1).any(char::is_uppercase) && s.chars().any(char::is_lowercase)
}
pub const SUGGESTIONS: [&str; 6] = ["Talkty", "Hephaestus", "Codex", "AGY", "Gemini", "Claude"];
fn named_tool(term: &str) -> bool {
    SUGGESTIONS.contains(&term)
        || matches!(
            term,
            "macOS" | "iOS" | "GitHub" | "PostgreSQL" | "OpenAI" | "ChatGPT"
        )
}
fn has_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

// Keep exact URLs, emails, files, flags, code and paths intact, even if a rule
// matches part of one. A backtick to end of input is also treated as literal.
static PROTECTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\x60[^\x60]*(?:\x60|$)|(?:https?://|file://|www\.)\S+|\S*[@\\/_=]\S*|--[\w-]+|\b(?:[\w-]+\.)+[a-z0-9]{1,14}\b"
).unwrap()
});
static COMMAND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)^\s*(?:git|cd|npm|npx|pnpm|yarn|dotnet|cargo|python|pip|docker|kubectl|curl|mkdir|grep|rg|ssh|sudo|go test)\s"
).unwrap()
});

/// One vote per take, and only for distinctive spelling. Do not collect
/// ordinary title-case nouns, noise annotations, command arguments or secrets.
pub fn observations(raw: &str) -> Vec<String> {
    if raw.contains('\x60') {
        return Vec::new();
    }
    let mut result = Vec::new();
    for line in raw.lines().filter(|line| !COMMAND.is_match(line)) {
        for token in line.split_whitespace() {
            let word = token.trim_matches([',', '.', ':', ';', '!', '?']);
            if !(5..=24).contains(&word.chars().count())
                || !word.chars().all(char::is_alphabetic)
                || (!distinctive(word) && !named_tool(word))
                || word.chars().filter(|c| c.is_uppercase()).count() > 5
                || result.iter().any(|w| w == word)
            {
                continue;
            }
            result.push(word.to_string());
            if result.len() == 12 {
                return result;
            }
        }
    }
    result
}
/// Only a consistent case pattern can become active. A title-cased name
/// needs three takes, an internal capital needs two. Ambiguity stays literal.
pub fn learn<'a>(votes: impl IntoIterator<Item = &'a [String]>) -> Vec<String> {
    let mut forms = BTreeMap::<String, BTreeMap<&str, (usize, usize)>>::new();
    for (age, words) in votes.into_iter().take(50).enumerate() {
        let mut seen = HashSet::new();
        for word in words {
            let lower = word.to_lowercase();
            if seen.insert(lower.clone()) {
                forms
                    .entry(lower)
                    .or_default()
                    .entry(word.as_str())
                    .or_insert((0, age))
                    .0 += 1;
            }
        }
    }
    let mut accepted = Vec::new();
    for variants in forms.values() {
        if variants.len() != 1 {
            continue;
        }
        let (&word, &(n, age)) = variants.first_key_value().unwrap();
        if n >= if distinctive(word) { 2 } else { 3 } {
            accepted.push((std::cmp::Reverse(n), age, word));
        }
    }
    accepted.sort();
    accepted
        .into_iter()
        .take(24)
        .map(|(_, _, word)| word.to_owned())
        .collect()
}

#[derive(Default)]
struct Node {
    next: BTreeMap<char, usize>,
    output: Option<Rule>,
}
struct Rule {
    to: String,
    exact: bool,
    explicit: bool,
}
/// Match against original input, never a previous replacement. Longest
/// matches win within a class, and explicit rules outrank inferred spelling.
pub struct Replacements(Vec<Node>);

fn split_capitals(term: &str) -> String {
    let mut previous_lower = false;
    let mut result = String::new();
    for c in term.chars() {
        if previous_lower && c.is_uppercase() {
            result.push(' ');
        }
        result.push(c);
        previous_lower = c.is_lowercase();
    }
    result
}
impl Replacements {
    pub fn new(dictionary: &Dictionary) -> Self {
        Self::with_learned(dictionary, &[])
    }
    pub fn with_learned(d: &Dictionary, learned: &[String]) -> Self {
        let mut book = Self(vec![Node::default()]);
        for word in learned {
            book.insert(word, word, true, false);
        }
        for term in d.terms.iter().rev() {
            // Short acronyms and generic words (Go, ARM, IDE) are hints, not
            // replacements. Never silently change everyday English or Croatian.
            if !(named_tool(term)
                || distinctive(term)
                || (d.personal(term)
                    && term.chars().count() >= 5
                    && term.starts_with(char::is_uppercase)
                    && term.chars().any(char::is_lowercase)))
            {
                continue;
            }
            book.insert(term, term, true, false);
            if distinctive(term) && term.starts_with(char::is_uppercase) {
                let spaced = split_capitals(term);
                if spaced != *term {
                    book.insert(&spaced, term, true, false);
                }
            }
        }
        let exact: HashSet<_> = d.exact.iter().map(|k| k.to_lowercase()).collect();
        for (from, to) in &d.replace {
            let preserve = exact.contains(&from.to_lowercase()) || distinctive(to);
            book.insert(from, to, preserve, true);
        }
        book
    }
    fn insert(&mut self, source: &str, to: &str, exact: bool, explicit: bool) {
        let key = source
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if key.is_empty() {
            return;
        }
        let mut node = 0;
        for c in key.chars() {
            node = if let Some(&next) = self.0[node].next.get(&c) {
                next
            } else {
                let next = self.0.len();
                self.0.push(Node::default());
                self.0[node].next.insert(c, next);
                next
            }
        }
        self.0[node].output = Some(Rule {
            to: to.to_string(),
            exact,
            explicit,
        });
    }
    fn find<'a>(&'a self, s: &str) -> Option<(usize, &'a Rule)> {
        let mut node = 0;
        let mut best = None::<(usize, &Rule)>;
        let mut space = false;
        for (pos, c) in s.char_indices() {
            if c == '\n' || c == '\r' {
                break;
            }
            if c.is_whitespace() && space {
                continue;
            }
            space = c.is_whitespace();
            let ch = if space
                || (matches!(c, '-' | '‐' | '‑') && !self.0[node].next.contains_key(&c))
            {
                ' '
            } else {
                c
            };
            for code in ch.to_lowercase() {
                let Some(&next) = self.0[node].next.get(&code) else {
                    return best;
                };
                node = next;
            }
            let end = pos + c.len_utf8();
            if let Some(rule) = &self.0[node].output
                && !s[end..].starts_with(has_word)
                && (rule.explicit || best.is_none_or(|(_, old)| !old.explicit))
            {
                best = Some((end, rule))
            }
        }
        best
    }
    pub fn apply(&self, s: String) -> String {
        if s.contains('\n') {
            return s
                .split('\n')
                .map(|line| self.apply(line.to_string()))
                .collect::<Vec<_>>()
                .join("\n");
        }
        if self.0.len() == 1 || COMMAND.is_match(&s) {
            return s;
        }
        let mut result = String::with_capacity(s.len());
        let mut cursor = 0;
        let mut protected = PROTECTED.find_iter(&s).peekable();
        while cursor < s.len() {
            if let Some(span) = protected.peek()
                && cursor >= span.start()
            {
                result.push_str(&s[cursor..span.end()]);
                cursor = span.end();
                protected.next();
                continue;
            }
            let part = &s[cursor..];
            if !s[..cursor].ends_with(has_word)
                && let Some((len, rule)) = self.find(part)
                && protected
                    .peek()
                    .is_none_or(|span| cursor + len <= span.start())
            {
                if !rule.exact
                    && part.starts_with(char::is_uppercase)
                    && rule.to.starts_with(char::is_lowercase)
                {
                    let mut chars = rule.to.chars();
                    result.extend(chars.next().unwrap().to_uppercase());
                    result.push_str(chars.as_str())
                } else {
                    result.push_str(&rule.to)
                }
                cursor += len;
            } else {
                let c = part.chars().next().unwrap();
                result.push(c);
                cursor += c.len_utf8();
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_pass_case_and_longest_phrase() {
        let d = Dictionary::parse(
            "PowerShell\nŠibenik",
            "a = b\nb = a\nnew = old\nnew york = NYC\n!foo = iOS",
        )
        .unwrap();
        let r = Replacements::new(&d);
        assert_eq!(
            r.apply("a b new york new. Foo. power-shell šibenik".into()),
            "b a NYC old. iOS. PowerShell Šibenik"
        );
        assert_eq!(r.apply("alpha new     york".into()), "alpha NYC");
    }
    #[test]
    fn safe_cross_engine_spelling() {
        let r = Replacements::new(&CODING);
        for raw in [
            "use type script and post gres",
            "use typescript and postgresql",
            "use type-script and postgreSQL",
        ] {
            assert_eq!(r.apply(raw.into()), "use TypeScript and PostgreSQL");
        }
        for raw in [
            "go and react with rust",
            "https://foo.org/github",
            "git push github main",
            "github@domain.com",
            "C:\\files\\github.rs",
            "mygithub",
            "api_key",
            "use \x60github\x60 here",
            "--github",
            "chat.gpt",
        ] {
            assert_eq!(r.apply(raw.to_owned()), raw)
        }
    }
    #[test]
    fn observations_are_conservative() {
        let one = observations(
            "Please try AcmeCloud and AcmeCloud again with Hephaestus www.WebSite.dev hello@OtherName.io PlainWord2029.",
        );
        assert_eq!(one, ["AcmeCloud", "Hephaestus"]);
        assert!(learn([one.as_slice()]).is_empty());
        assert_eq!(learn([one.as_slice(); 2]), ["AcmeCloud"]);
        let words = learn([one.as_slice(); 3]);
        assert_eq!(words, ["AcmeCloud", "Hephaestus"]);
        let r = Replacements::with_learned(&Dictionary::default(), &words);
        assert_eq!(
            r.apply("use acmecloud in hephaestus, myacmecloud".into()),
            "use AcmeCloud in Hephaestus, myacmecloud"
        );
        assert!(observations("git checkout BrandName").is_empty());
        assert!(observations("An ordinary string. Another sentence.").is_empty());
    }
    #[test]
    fn no_passive_prose_or_whisper_noise() {
        let mut d = CODING.clone();
        d.add_hint("Go");
        let r = Replacements::new(&d);
        for raw in [
            "left arm, a clean rag, go home",
            "Marko ide doma",
            "use state here",
        ] {
            assert_eq!(r.apply(raw.into()), raw)
        }
        assert!(
            observations(
                "Whatever (Applause) (Laughter) [Silence] German Beispiel\nBäume Freundin"
            )
            .is_empty()
        );
        assert_eq!(observations("use DevStudio."), ["DevStudio"]);
        assert_eq!(
            r.apply("git checkout github\ntry post gres".into()),
            "git checkout github\ntry PostgreSQL"
        );
    }
    #[test]
    fn explicit_edits_override_observations() {
        let d = Dictionary::parse("", "acmecloud = Design Kit").unwrap();
        assert_eq!(
            Replacements::with_learned(&d, &["AcmeCloud".into()]).apply("acmecloud".into()),
            "Design Kit"
        );
        let a = vec!["AcmeCloud".to_owned()];
        let b = vec!["ACMECloud".to_owned()];
        assert!(learn([a.as_slice(), a.as_slice(), b.as_slice()]).is_empty());
    }
}
