use super::*;
use duet_rules::dictionary::{self, ImportError, MAX_WORD_CHARS, MAX_WORDS, normalize_word};
use std::collections::HashSet;

const PAGE_SIZE: usize = 8;

#[derive(Default)]
pub(super) struct DictionaryEditor {
    pub page: usize,
    pub filter: String,
    pub custom: Option<Vec<String>>,
    removed: Vec<(usize, String)>,
}

impl DictionaryEditor {
    pub(super) fn load() -> Self {
        Self {
            custom: platform::load_dictionary(),
            ..Self::default()
        }
    }

    fn words(&self) -> &[String] {
        self.custom
            .as_deref()
            .unwrap_or_else(|| dictionary::default_words())
    }
}

impl State {
    pub(super) fn enough_words(&mut self) -> bool {
        let min = self.prefs.settings.word_count();
        if self.dictionary.words().len() >= min {
            return true;
        }
        self.msg = format!("В словаре должно быть хотя бы {min} слов для этой партии.");
        false
    }

    fn save_words(&mut self, words: Vec<String>) -> bool {
        if let Err(error) = platform::save_dictionary(&words) {
            self.msg = format!("Не удалось сохранить словарь. {error}");
            return false;
        }
        self.dictionary.custom = Some(words);
        true
    }

    pub(super) fn add_word(&mut self, value: &str) {
        let Some(word) = normalize_word(value) else {
            self.msg = format!("Введите одно слово до {MAX_WORD_CHARS} букв. Допускается дефис.");
            return;
        };
        self.add_words(vec![word], false);
    }

    pub(super) fn import_words(&mut self, file: Result<Vec<u8>, platform::WordFileError>) {
        self.dirty = true;
        let parsed = match file {
            Ok(bytes) => dictionary::import_words(&bytes),
            Err(platform::WordFileError::TooLarge) => Err(ImportError::TooLarge),
            Err(platform::WordFileError::Read) => {
                self.msg = "Не удалось прочитать файл.".into();
                return;
            }
        };
        match parsed {
            Ok(words) => self.add_words(words, true),
            Err(error) => {
                self.msg = match error {
                    ImportError::TooLarge => "Файл больше 192 КиБ.".into(),
                    ImportError::Encoding => "Сохраните файл в кодировке UTF-8.".into(),
                    ImportError::Empty => "Файл пуст.".into(),
                    ImportError::InvalidLine(line) => {
                        format!("В строке {line} должно быть одно слово до {MAX_WORD_CHARS} букв.")
                    }
                    ImportError::TooMany => {
                        format!("Файл должен содержать не больше {MAX_WORDS} строк.")
                    }
                };
            }
        }
    }

    fn add_words(&mut self, incoming: Vec<String>, from_file: bool) {
        let mut words = self.dictionary.words().to_vec();
        let original = words.len();
        let total = incoming.len();
        let mut seen: HashSet<_> = words.iter().cloned().collect();
        words.extend(
            incoming
                .into_iter()
                .filter(|word| seen.insert(word.clone())),
        );
        let added = words.len() - original;
        if added == 0 {
            self.msg = if from_file {
                "Все слова из файла уже есть в словаре."
            } else {
                "Это слово уже есть в словаре."
            }
            .into();
        } else if words.len() > MAX_WORDS {
            self.msg =
                format!("Словарь вмещает до {MAX_WORDS} слов. Освободите место и повторите.");
        } else if self.save_words(words) {
            self.dictionary
                .removed
                .retain(|(_, word)| !seen.contains(word));
            self.dictionary.filter.clear();
            self.dictionary.page = original / PAGE_SIZE;
            self.msg = if from_file {
                format!("Добавлено {added}. Пропущено повторов: {}.", total - added)
            } else {
                "Слово добавлено.".into()
            };
        }
    }

    pub(super) fn remove_word(&mut self, index: usize) {
        let mut words = self.dictionary.words().to_vec();
        if index >= words.len() {
            return;
        }
        let removed = words.remove(index);
        if self.save_words(words) {
            self.msg = format!("Удалено «{removed}».");
            self.dictionary.removed.push((index, removed));
        }
    }

    pub(super) fn undo_word(&mut self) {
        let Some((index, word)) = self.dictionary.removed.last().cloned() else {
            return;
        };
        let mut words = self.dictionary.words().to_vec();
        if words.len() == MAX_WORDS {
            self.msg = "Освободите одно место в словаре, чтобы вернуть слово.".into();
            return;
        }
        let index = index.min(words.len());
        words.insert(index, word.clone());
        if self.save_words(words) {
            self.dictionary.removed.pop();
            self.dictionary.filter.clear();
            self.dictionary.page = index / PAGE_SIZE;
            self.msg = format!("Восстановлено «{word}».");
        }
    }
}

pub(super) fn draw(parent: &mut ChildSpawnerCommands, skin: &Skin<'_>, state: &State) {
    let editor = &state.dictionary;
    let words = editor.words();
    title(parent, skin, "Словарь");
    body(parent, skin, format!("Слов в списке: {}", words.len()));
    button(
        parent,
        skin,
        "К настройкам игры",
        Click::Page(Page::Setup),
        false,
    );
    row(parent, |child| {
        button(
            child,
            skin,
            "Добавить слово",
            Click::Edit(Field::Word),
            true,
        );
        button(child, skin, "Импорт .txt", Click::ImportWords, false);
        button(child, skin, "Найти", Click::Edit(Field::WordSearch), false);
    });
    body(parent, skin, "Файл .txt в UTF-8, одно слово на строку.");
    if !editor.removed.is_empty() {
        button(parent, skin, "Отменить удаление", Click::UndoWord, false);
    }
    if !state.msg.is_empty() {
        body(parent, skin, &state.msg);
    }
    if !editor.filter.is_empty() {
        body(parent, skin, format!("Поиск · {}", editor.filter));
    }
    let matches: Vec<_> = words
        .iter()
        .enumerate()
        .filter(|(_, word)| word.contains(&editor.filter))
        .collect();
    if matches.is_empty() {
        body(
            parent,
            skin,
            if words.is_empty() {
                "Словарь пуст."
            } else {
                "Слова не найдены."
            },
        );
        return;
    }
    let pages = matches.len().div_ceil(PAGE_SIZE);
    let page = editor.page.min(pages - 1);
    if pages > 1 {
        row(parent, |child| {
            if page > 0 {
                button(child, skin, "Назад", Click::WordPage(page - 1), false);
            }
            if page + 1 < pages {
                button(child, skin, "Дальше", Click::WordPage(page + 1), false);
            }
        });
        body(parent, skin, format!("Страница {} из {pages}", page + 1));
    }
    for &(index, word) in matches.iter().skip(page * PAGE_SIZE).take(PAGE_SIZE) {
        parent
            .spawn(Node {
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: px(10),
                padding: UiRect::left(px(10)),
                ..default()
            })
            .with_children(|entry| {
                text(entry, skin, word, 19.0, skin.colors.ink);
                button(entry, skin, "Удалить", Click::RemoveWord(index), false);
            });
    }
}
