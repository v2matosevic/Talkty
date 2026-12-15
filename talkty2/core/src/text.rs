#[cfg(test)]
use super::Dictionary;
use regex::Regex;
use std::sync::LazyLock;
macro_rules! re {
    ($name:ident,$expr:literal) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($expr).unwrap());
    };
}
re!(
    LITERAL,
    r"(?i)\x60|(?:^|\s)(?:(?:https?|file)://|(?:[A-Za-z]:|\.{1,2})?[/\\]\S|[\w.-]+[/\\][\w.-]+|--?[\w-]+(?:\s|=|$)|\w[\w.-]*\.[a-z0-9]{1,10}(?:\s|$)|[cf]#|c\+\+)|^\s*(?:git|cd|ls|pwd|npm|npx|pnpm|yarn|dotnet|cargo|python|pip|docker|kubectl|curl|node|mkdir|grep|rg|ssh|sudo|go test)(?:\s|$)"
);
re!(
    INTENT,
    r"(?i)\b(?:subtitles?|captions?|literal(?:ly)?|closing line|quote|phrase|include the words|write the words)\b"
);
re!(
    NOISE,
    r"(?i)\s*(?:\[(?:music|blank_audio|silence|applause)\]|\((?:music|silence|applause|laughing|laughter)\)|♪+)\s*"
);
re!(
    ENDING,
    r"(?i)\s+(?:thank(?:s| you)? for (?:watching|listening)|please (?:subscribe|like(?:\s+and\s+subscribe)?)|subscribe to (?:my|the) channel|don'?t forget to (?:subscribe|like))\.?\s*$"
);
re!(SPACES, r"  +");
re!(DOT, r"(\w)\.\.(\s|$)");
re!(BREAK, r"\.\s+([a-z])");
pub fn join(parts: &[String]) -> String {
    let mut result = String::new();
    let mut prev = false;
    for part in parts {
        let literal = LITERAL.is_match(part);
        let p = if !literal && parts.len() > 1 {
            part.trim()
                .trim_start_matches("...")
                .trim_end_matches("...")
                .trim()
        } else {
            part.trim()
        };
        if p.is_empty() {
            continue;
        }
        if !result.is_empty() {
            if !literal
                && !prev
                && result.ends_with(['.', '!', '?'])
                && p.starts_with(char::is_lowercase)
            {
                result.pop();
            }
            result.push(' ');
        }
        result.push_str(p);
        prev = literal;
    }
    result
}
pub fn strip(t: &str) -> String {
    if LITERAL.is_match(t) || INTENT.is_match(t) {
        return t.trim().into();
    }
    let s = NOISE.replace_all(t, " ");
    let s = ENDING.replace(s.trim(), "");
    SPACES.replace_all(s.trim(), " ").into_owned()
}

pub use crate::vocabulary::Replacements;
pub fn punctuate(t: &str) -> String {
    let t = t.trim();
    if t.is_empty() || LITERAL.is_match(t) {
        return t.into();
    }
    let mut tmp = String::new();
    let mut pos = 0;
    for m in BREAK.find_iter(t) {
        let before = &t[..m.start()];
        let next = t[m.end() - 1..]
            .split(|c: char| !c.is_alphanumeric())
            .next()
            .unwrap_or("");
        if before.ends_with('.')
            || next.chars().any(char::is_uppercase)
            || crate::CODING.terms.iter().any(|t| t == next)
            || [
                "e.g", "i.e", "etc", "vs", "cf", "approx", "incl", "npr", "tj", "itd",
            ]
            .contains(&before.split_whitespace().next_back().unwrap_or(""))
        {
            continue;
        }
        tmp.push_str(&t[pos..m.start()]);
        tmp.push(' ');
        pos = m.end() - 1;
    }
    tmp.push_str(&t[pos..]);
    let mut cleaned = SPACES
        .replace_all(&DOT.replace_all(&tmp, "$1.$2"), " ")
        .into_owned();
    if !cleaned.ends_with(['!', '?', '.', ',']) {
        cleaned.push('.')
    }
    cleaned
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literals() {
        for s in [
            "git reset --soft HEAD~1",
            "https://talkty.app/a",
            "C:\\work\\main.rs",
            "cargo  run",
            "dotnet test",
            "./hello.sh",
        ] {
            assert_eq!(punctuate(s), s)
        }
    }
    #[test]
    fn words() {
        let r = Replacements::new(&super::super::CODING);
        assert_eq!(
            r.apply("Post gres not mypost gres".into()),
            "PostgreSQL not mypost gres"
        );
        let mut d = Dictionary::default();
        d.replace.insert("C++".into(), "cpp".into());
        d.exact.push("C++".into());
        assert_eq!(Replacements::new(&d).apply("C++ C++".into()), "cpp cpp")
    }
    #[test]
    fn prose() {
        assert_eq!(strip("Thank you for watching."), "Thank you for watching.");
        assert_eq!(strip("Example. Thanks for watching."), "Example.");
        assert_eq!(
            strip("Include the words thanks for watching."),
            "Include the words thanks for watching."
        );
        assert_eq!(strip("[MUSIC]"), "");
        assert_eq!(punctuate("Try. a test.."), "Try a test.");
        assert_eq!(
            punctuate("Ready. kubectl is up. iOS works."),
            "Ready. kubectl is up. iOS works."
        );
        assert_eq!(punctuate("Primjer, npr. ovdje."), "Primjer, npr. ovdje.");
        assert_eq!(punctuate("e.g. abc..."), "e.g. abc...");
        assert_eq!(
            join(&["Please.".into(), "keep this".into()]),
            "Please keep this"
        )
    }

    #[test]
    fn legacy_substitutions() {
        let d = Dictionary::parse(
            "  Čakovec  \r\n\n",
            "cube cuddle => kubectl\r\npost gres -> PostgreSQL\n!Čako = Čakovec",
        )
        .unwrap();
        assert_eq!(d.terms, ["Čakovec"]);
        assert_eq!(
            Replacements::new(&d).apply("cube cuddle post gres Čako".into()),
            "kubectl PostgreSQL Čakovec"
        );
        assert!(Dictionary::parse("", " =>bad").is_err());
        assert_eq!(
            Dictionary::parse("", "one => first\nONE -> next")
                .unwrap()
                .replace
                .len(),
            1
        );
    }
    #[test]
    fn legacy_no_speech_and_punctuation() {
        for t in [
            "I need to call you",
            "Okay, bye.",
            "You should subscribe.",
            "Thanks for listening to my idea about the feature.",
            "I want to thank you for being here",
        ] {
            assert_eq!(strip(t), t)
        }
        for (raw, expected) in [
            ("This is my idea. Thanks for watching.", "This is my idea."),
            ("Great feature. Please subscribe.", "Great feature."),
            ("Hello [MUSIC] world", "Hello world"),
            ("Some text ♪♪ more text", "Some text more text"),
            ("Hello (music) world", "Hello world"),
        ] {
            assert_eq!(strip(raw), expected)
        }
        for t in [
            "Use e.g. the config file.",
            "The new one vs. the old one.",
            "Files, folders, etc. and so on.",
            "That is i.e. the main point.",
        ] {
            assert_eq!(punctuate(t), t)
        }
        assert_eq!(punctuate("Hello.. world"), "Hello. world.");
        assert_eq!(
            join(&["So what is the best...".into(), "...cold water".into()]),
            "So what is the best cold water"
        );
    }
}
