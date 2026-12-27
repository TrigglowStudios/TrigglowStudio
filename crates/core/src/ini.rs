//! OBS's .ini files, edited in place: everything we don't touch, line endings included, stays as it was.

pub struct Ini {
    lines: Vec<String>,
    eol: &'static str,
}

fn is_header(line: &str) -> bool {
    let l = line.trim();
    l.len() > 2 && l.starts_with('[') && l.ends_with(']')
}

fn key_value(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once('=')?;
    let key = key.trim();
    (!key.is_empty() && !key.starts_with([';', '#'])).then(|| (key, value.trim()))
}

impl Ini {
    pub fn parse(raw: Option<&str>) -> Ini {
        let raw = raw.unwrap_or_default();
        let lines = if raw.is_empty() { Vec::new() } else { raw.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned()).collect() };
        Ini { lines, eol: if raw.contains("\r\n") { "\r\n" } else { "\n" } }
    }

    /// The lines of a section, without its header.
    fn section(&self, name: &str) -> Option<std::ops::Range<usize>> {
        let header = format!("[{name}]");
        let start = self.lines.iter().position(|l| l.trim() == header)? + 1;
        let end = self.lines[start..].iter().position(|l| is_header(l)).map_or(self.lines.len(), |i| start + i);
        Some(start..end)
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.lines[self.section(section)?].iter().filter_map(|l| key_value(l)).find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    /// Sets a key, adding it (and its section) when missing.
    pub fn set(&mut self, section: &str, key: &str, value: &str) {
        let entry = format!("{key}={value}");
        let Some(range) = self.section(section) else {
            if self.lines.last().is_some_and(|l| !l.trim().is_empty()) {
                self.lines.push(String::new());
            }
            self.lines.extend([format!("[{section}]"), entry]);
            return;
        };
        if let Some(line) = self.lines[range.clone()].iter_mut().find(|l| key_value(l).is_some_and(|(k, _)| k == key)) {
            *line = entry;
            return;
        }
        // Before the blank line that separates sections.
        let blank = self.lines[range.clone()].iter().rev().take_while(|l| l.trim().is_empty()).count();
        self.lines.insert(range.end - blank, entry);
    }
}

impl std::fmt::Display for Ini {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}{}", self.lines.join(self.eol).trim_end(), self.eol)
    }
}

/// OBS escapes backslashes and line breaks in the text it saves in its .ini files.
pub fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\r', "\\r").replace('\n', "\\n")
}

pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        let real = match (c, chars.peek()) {
            ('\\', Some('\\')) => '\\',
            ('\\', Some('n')) => '\n',
            ('\\', Some('r')) => '\r',
            _ => {
                out.push(c);
                continue;
            }
        };
        chars.next();
        out.push(real);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_one_key_and_keeps_the_rest() {
        let raw = "[A]\r\n; note=1\r\nx = 1\r\n\r\n[B]\r\ny=2\r\n";
        let mut ini = Ini::parse(Some(raw));
        assert_eq!(ini.to_string(), raw);
        assert_eq!((ini.get("A", "x"), ini.get("A", "note"), ini.get("A", "y"), ini.get("C", "x")), (Some("1"), None, None, None));
        ini.set("A", "z", "3");
        ini.set("B", "y", "4");
        ini.set("C", "w", "5");
        assert_eq!(ini.to_string(), "[A]\r\n; note=1\r\nx = 1\r\nz=3\r\n\r\n[B]\r\ny=4\r\n\r\n[C]\r\nw=5\r\n");
    }

    #[test]
    fn escapes_like_obs() {
        for s in [r#"{"t":"a \"b\""}"#, "C:\\new\\rec", "a\nb\r"] {
            assert_eq!(unescape(&escape(s)), s);
        }
        assert_eq!(escape(r#"\""#), r#"\\""#);
        assert_eq!(unescape(r"\d\"), r"\d\");
    }
}
