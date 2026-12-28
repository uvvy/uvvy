use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

fn fold(text: &str) -> String {
    text.nfkc()
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .replace('ß', "ss")
        .replace('ς', "σ")
}

fn hashtag(text: &str, tag: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric() && !is_combining_mark(c) && c != '_' && c != '#')
        .any(|token| token == tag)
}

#[derive(Default)]
pub struct Fields<'a> {
    pub account: &'a str,
    pub sender: &'a str,
    pub media: &'a str,
    pub thread: Option<u64>,
    pub timestamp: i64,
    pub tags: &'a str,
    pub flags: &'a str,
    pub role: &'a str,
    pub pack: &'a str,
    pub folder: &'a str,
}

pub struct Query {
    text: String,
    conditions: Vec<(String, String)>,
}

impl Query {
    pub fn new(input: &str) -> Self {
        let mut words = vec![];
        let mut conditions = vec![];
        let mut quoted = false;
        let mut tokens = Vec::new();
        let mut token = String::new();
        for ch in fold(input).chars() {
            if ch == '"' {
                quoted = !quoted;
            } else if !quoted && ch.is_whitespace() {
                if !token.is_empty() {
                    tokens.push(std::mem::take(&mut token));
                }
            } else {
                token.push(ch);
            }
        }
        if !token.is_empty() {
            tokens.push(token);
        }
        for word in tokens.iter().map(String::as_str) {
            if let Some((key, value)) = word.split_once(':')
                && !value.is_empty()
                && matches!(
                    key,
                    "account"
                        | "from"
                        | "type"
                        | "thread"
                        | "date"
                        | "before"
                        | "after"
                        | "tag"
                        | "is"
                        | "role"
                        | "pack"
                        | "folder"
                )
            {
                conditions.push((key.into(), value.into()));
            } else if word.starts_with('#') && word.len() > 1 {
                conditions.push(("#".into(), word.into()));
            } else {
                words.push(word)
            }
        }
        Self {
            text: words.join(" "),
            conditions,
        }
    }

    pub(super) fn filters_only(&self) -> Self {
        Self {
            text: String::new(),
            conditions: self.conditions.clone(),
        }
    }

    pub fn matches(&self, parts: &[&str], f: Fields<'_>) -> bool {
        if !self.text.is_empty() && !parts.iter().any(|part| fold(part).contains(&self.text)) {
            return false;
        }
        self.conditions.iter().all(|(key, value)| {
            let has = |s: &str| fold(s).contains(value);
            let exact = |s: &str| fold(s).split_whitespace().any(|v| v == value);
            match key.as_str() {
                "#" => parts.iter().any(|s| hashtag(&fold(s), value)),
                "account" => has(f.account) || has(&f.account.replace(" · ", "/")),
                "from" => has(f.sender),
                "type" => exact(f.media),
                "thread" => f.thread.is_some_and(|id| id.to_string() == *value),
                "tag" => exact(f.tags),
                "is" => exact(f.flags),
                "role" => exact(f.role),
                "pack" => has(f.pack),
                "folder" => has(f.folder),
                "date" | "before" | "after" => {
                    let Some(date) = chrono::DateTime::from_timestamp(f.timestamp, 0)
                        .filter(|_| f.timestamp != 0)
                    else {
                        return false;
                    };
                    let Ok(test) = chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d") else {
                        return false;
                    };
                    match key.as_str() {
                        "before" => date.date_naive() < test,
                        "after" => date.date_naive() > test,
                        _ => date.date_naive() == test,
                    }
                }
                _ => false,
            }
        })
    }

    #[cfg(feature = "live")]
    pub fn remote_text(&self) -> String {
        if self.text.is_empty() {
            self.conditions
                .iter()
                .find(|(k, _)| k == "#")
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        } else {
            self.text.clone()
        }
    }
}
