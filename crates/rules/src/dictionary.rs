use std::{collections::HashSet, sync::OnceLock};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

pub const MAX_WORDS: usize = 1000;
pub const MAX_WORD_CHARS: usize = 32;
pub const MAX_WORD_FILE_BYTES: usize = 192 * 1024;

pub fn default_words() -> &'static [String] {
    static WORDS: OnceLock<Vec<String>> = OnceLock::new();
    WORDS.get_or_init(|| {
        include_str!("../words.txt")
            .lines()
            .map(str::to_owned)
            .collect()
    })
}

pub fn normalize_word(input: &str) -> Option<String> {
    let word: String = input
        .trim()
        .chars()
        .flat_map(char::to_lowercase)
        .nfc()
        .collect();
    if word.chars().count() > MAX_WORD_CHARS {
        return None;
    }
    word.split('-')
        .all(|part| {
            let mut chars = part.chars();
            chars.next().is_some_and(char::is_alphabetic)
                && chars.all(|c| c.is_alphabetic() || is_combining_mark(c))
        })
        .then_some(word)
}

#[derive(Debug, PartialEq, Eq)]
pub enum ImportError {
    TooLarge,
    Encoding,
    Empty,
    InvalidLine(usize),
    TooMany,
}

pub fn import_words(bytes: &[u8]) -> Result<Vec<String>, ImportError> {
    if bytes.len() > MAX_WORD_FILE_BYTES {
        return Err(ImportError::TooLarge);
    }
    let input = std::str::from_utf8(bytes).map_err(|_| ImportError::Encoding)?;
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut words = Vec::new();
    for (line, value) in input.lines().enumerate() {
        if words.len() == MAX_WORDS {
            return Err(ImportError::TooMany);
        }
        words.push(normalize_word(value).ok_or(ImportError::InvalidLine(line + 1))?);
    }
    if words.is_empty() {
        return Err(ImportError::Empty);
    }
    Ok(words)
}

pub fn valid_dictionary(words: &[String]) -> bool {
    words.len() <= MAX_WORDS
        && words.iter().collect::<HashSet<_>>().len() == words.len()
        && words
            .iter()
            .all(|word| normalize_word(word).as_ref() == Some(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_checks_each_line_and_supports_unicode_text_files() {
        assert_eq!(
            import_words("\u{feff}БЕЛКА\r\nжар-птица\r\n".as_bytes()).unwrap(),
            ["белка", "жар-птица"]
        );
        assert_eq!(
            import_words("облако\nдва слова\nмишка".as_bytes()),
            Err(ImportError::InvalidLine(2))
        );
        assert_eq!(
            import_words("облако\n\nмишка".as_bytes()),
            Err(ImportError::InvalidLine(2))
        );
        assert_eq!(import_words(&[255]), Err(ImportError::Encoding));
        assert_eq!(normalize_word("Е\u{308}Ж"), Some("ёж".to_owned()));
        assert!(valid_dictionary(default_words()));
    }
}
