//! Cells of CSV files that people open in a spreadsheet.

/// A cell. Spreadsheets run what starts like a formula, and anybody can send an event or an
/// answer, so such a text gets an apostrophe in front. Numbers stay numbers. A text that has
/// the apostrophe already gets another one, so that the two can be told apart.
pub fn cell(text: &str) -> String {
    // Also behind spaces, and as the wide characters of East Asian keyboards.
    let bare = text.trim_start_matches('\'');
    let first = bare.trim_start().chars().next();
    let is_formula = first.is_some_and(|c| "=+-@＝＋－＠".contains(c));
    let risky = is_formula || bare.starts_with(['\t', '\r', '\n']);
    let risky = risky && text.parse::<f64>().is_err();
    let text = if risky {
        format!("'{text}")
    } else {
        text.to_owned()
    };
    match text.contains([',', '"', '\n', '\r']) {
        true => format!("\"{}\"", text.replace('"', "\"\"")),
        false => text,
    }
}

/// Adds a line with these cells.
pub fn push_line<'a>(out: &mut String, cells: impl IntoIterator<Item = &'a str>) {
    for (index, text) in cells.into_iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&cell(text));
    }
    out.push_str("\r\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells() {
        for (text, expected) in [
            ("plain", "plain"),
            ("a,b", "\"a,b\""),
            ("say \"hi\"", "\"say \"\"hi\"\"\""),
            ("two\nlines", "\"two\nlines\""),
            ("=1+1", "'=1+1"),
            ("  =cmd|' /C calc'!A0", "'  =cmd|' /C calc'!A0"),
            ("+49 30 1", "'+49 30 1"),
            ("@SUM(A1,B1)", "\"'@SUM(A1,B1)\""),
            ("＝1", "'＝1"),
            ("\tx", "'\tx"),
            ("-5", "-5"),
            ("-1.5e3", "-1.5e3"),
            ("-5+2", "'-5+2"),
            ("'=1", "''=1"),
            ("'''-5", "''''-5"),
            ("'quoted", "'quoted"),
            ("", ""),
        ] {
            assert_eq!(cell(text), expected, "{text}");
        }
        let mut line = String::new();
        push_line(&mut line, ["a", "=b", "c,d"]);
        assert_eq!(line, "a,'=b,\"c,d\"\r\n");
    }
}
