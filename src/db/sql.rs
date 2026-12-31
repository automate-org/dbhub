/// Split a SQL script into individual statements on semicolons that are not
/// inside quotes, comments or PostgreSQL dollar-quoted strings.
pub fn split_statements(sql: &str) -> Vec<String> {
    let bytes = sql.as_bytes();
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut i = 0usize;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum State {
        Normal,
        SingleQuote,
        DoubleQuote,
        Backtick,
        LineComment,
        BlockComment,
        DollarQuote,
    }

    let mut state = State::Normal;
    let mut dollar_tag: Option<String> = None;

    while i < bytes.len() {
        let b = bytes[i];
        let ch = sql[i..].chars().next().unwrap();

        match state {
            State::Normal => {
                if b == b'\'' {
                    current.push('\'');
                    i += 1;
                    state = State::SingleQuote;
                } else if b == b'"' {
                    current.push('"');
                    i += 1;
                    state = State::DoubleQuote;
                } else if b == b'`' {
                    current.push('`');
                    i += 1;
                    state = State::Backtick;
                } else if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
                    current.push_str("--");
                    i += 2;
                    state = State::LineComment;
                } else if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    current.push_str("/*");
                    i += 2;
                    state = State::BlockComment;
                } else if b == b'$' {
                    if let Some(tag) = parse_dollar_tag(&sql[i..]) {
                        current.push_str(&tag);
                        i += tag.len();
                        dollar_tag = Some(tag);
                        state = State::DollarQuote;
                    } else {
                        current.push('$');
                        i += 1;
                    }
                } else if b == b';' {
                    finish_statement(&mut statements, &mut current);
                    i += 1;
                } else {
                    current.push(ch);
                    i += ch.len_utf8();
                }
            }
            State::SingleQuote | State::DoubleQuote | State::Backtick => {
                let quote = match state {
                    State::SingleQuote => b'\'',
                    State::DoubleQuote => b'"',
                    _ => b'`',
                };

                if b == b'\\' {
                    current.push('\\');
                    i += 1;
                    if i < bytes.len() {
                        let next = sql[i..].chars().next().unwrap();
                        current.push(next);
                        i += next.len_utf8();
                    }
                } else if b == quote {
                    current.push(ch);
                    i += 1;
                    if bytes.get(i) == Some(&quote) {
                        current.push(ch);
                        i += 1;
                    } else {
                        state = State::Normal;
                    }
                } else {
                    current.push(ch);
                    i += ch.len_utf8();
                }
            }
            State::LineComment => {
                current.push(ch);
                i += ch.len_utf8();
                if b == b'\n' {
                    state = State::Normal;
                }
            }
            State::BlockComment => {
                if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    current.push_str("*/");
                    i += 2;
                    state = State::Normal;
                } else {
                    current.push(ch);
                    i += ch.len_utf8();
                }
            }
            State::DollarQuote => {
                if b == b'$'
                    && let Some(tag) = &dollar_tag
                    && sql[i..].starts_with(tag.as_str())
                {
                    current.push_str(tag);
                    i += tag.len();
                    dollar_tag = None;
                    state = State::Normal;
                } else {
                    current.push(ch);
                    i += ch.len_utf8();
                }
            }
        }
    }

    finish_statement(&mut statements, &mut current);
    statements
}

fn finish_statement(statements: &mut Vec<String>, current: &mut String) {
    let statement = current.trim();
    if !statement.is_empty() && has_code(statement) {
        statements.push(statement.to_string());
    }
    current.clear();
}

/// Parse a leading PostgreSQL dollar-quote tag such as `$$` or `$body$`.
fn parse_dollar_tag(source: &str) -> Option<String> {
    let rest = source.strip_prefix('$')?;
    for (ix, ch) in rest.char_indices() {
        if ch == '$' {
            return Some(source[..ix + 2].to_string());
        }
        if !(ch.is_ascii_alphanumeric() || ch == '_') {
            return None;
        }
    }
    None
}

/// Returns true when the text contains anything other than whitespace and comments.
fn has_code(source: &str) -> bool {
    let bytes = source.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
        } else if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::split_statements;

    #[test]
    fn splits_basic_statements() {
        let statements = split_statements("SELECT 1; SELECT 2;;");
        assert_eq!(statements, vec!["SELECT 1", "SELECT 2"]);
    }

    #[test]
    fn keeps_semicolons_inside_strings_and_comments() {
        let sql = "INSERT INTO t VALUES ('a;b', \"c;d\"); -- trailing; comment\nSELECT 1";
        let statements = split_statements(sql);
        assert_eq!(statements.len(), 2);
        assert!(statements[0].starts_with("INSERT INTO t"));
        assert!(statements[1].starts_with("-- trailing"));
    }

    #[test]
    fn handles_postgres_dollar_quotes() {
        let sql = "CREATE FUNCTION f() RETURNS text AS $$ SELECT ';'; $$ LANGUAGE sql; SELECT f();";
        let statements = split_statements(sql);
        assert_eq!(statements.len(), 2);
        assert!(statements[0].contains("$$"));
        assert_eq!(statements[1], "SELECT f()");
    }

    #[test]
    fn skips_comment_only_chunks() {
        let statements = split_statements("-- just a comment\n; /* another */ ;");
        assert!(statements.is_empty());
    }
}
