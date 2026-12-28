//! Tables in text files, with commas or tabs between the values.

/// How much of a table is shown.
pub const ROWS: usize = 100;
pub const COLUMNS: usize = 30;
/// The longest value that is shown whole, in letters.
const LETTERS: usize = 2000;

/// The first rows of a table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub rows: Vec<Vec<String>>,
    /// There is more in the file.
    pub cut: bool,
}

/// What stands between the values in a file with this name. `None`: it holds no table.
pub fn separator(path: &str) -> Option<char> {
    match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "csv" => Some(','),
        "tsv" => Some('\t'),
        _ => None,
    }
}

/// Reads a table. A value in quotes may have separators, line breaks and (doubled) quotes in it.
pub fn parse(text: &str, separator: char) -> Table {
    let mut table = Table::default();
    let mut signs = text.strip_prefix('\u{feff}').unwrap_or(text).chars().peekable();
    let (mut row, mut value, mut letters) = (vec![], String::new(), 0);
    let mut quoted = false;
    // Whether the last row has begun: a line break at the end of the file begins none.
    let mut begun = false;
    let mut finish = |row: &mut Vec<String>, value: &mut String, letters: &mut usize, cut: &mut bool| {
        *letters = 0;
        let value = std::mem::take(value);
        if row.len() < COLUMNS { row.push(value) } else { *cut = true }
    };
    while let Some(sign) = signs.next() {
        begun = true;
        // A second quote right after one in a value stands for a quote.
        let doubled = quoted && sign == '"' && signs.next_if_eq(&'"').is_some();
        if sign == '"' && !doubled && (quoted || value.is_empty()) {
            quoted = !quoted;
        } else if quoted || (sign != separator && sign != '\n' && sign != '\r') {
            letters += 1;
            if letters <= LETTERS { value.push(sign) } else { table.cut = true }
        } else {
            finish(&mut row, &mut value, &mut letters, &mut table.cut);
            if sign == separator {
                continue;
            }
            if sign == '\r' {
                signs.next_if_eq(&'\n');
            }
            table.rows.push(std::mem::take(&mut row));
            begun = false;
            if table.rows.len() == ROWS {
                table.cut |= signs.peek().is_some();
                return table;
            }
        }
    }
    if begun {
        finish(&mut row, &mut value, &mut letters, &mut table.cut);
        table.rows.push(row);
    }
    // The quote that ends the last value is in the part that was not read.
    table.cut |= quoted;
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str) -> Vec<Vec<String>> {
        parse(text, ',').rows
    }

    #[test]
    fn values_and_rows() {
        assert_eq!(rows("a,b\n1,2\n"), [["a", "b"], ["1", "2"]]);
        assert_eq!(rows("\u{feff}a,b\r\n1,2"), [["a", "b"], ["1", "2"]], "no last line break, and those of Windows");
        assert_eq!(rows("a,,\n\nb"), [vec!["a", "", ""], vec![""], vec!["b"]], "empty values and lines");
        assert_eq!(rows("\"Quay 4, east\",\"said \"\"no\"\"\",\"two\nlines\",x\"y\n"), [["Quay 4, east", "said \"no\"", "two\nlines", "x\"y"]]);
        assert_eq!(rows("\"\",\"a\"b"), [["", "ab"]]);
        assert_eq!(parse("a\tb,c\n", '\t').rows, [["a", "b,c"]]);
        assert_eq!(parse("", ','), Table::default());
    }

    #[test]
    fn what_is_not_shown_is_said() {
        let row = |n: usize| vec!["1"; n].join(",") + "\n";
        let table = |text: &str| parse(text, ',');
        assert!(!table(&row(COLUMNS)).cut);
        let wide = table(&row(COLUMNS + 1));
        assert!(wide.cut && wide.rows[0].len() == COLUMNS);
        assert!(!table(&row(1).repeat(ROWS)).cut);
        let long = table(&row(1).repeat(ROWS + 1));
        assert!(long.cut && long.rows.len() == ROWS);
        let value = table(&"\u{e9}".repeat(LETTERS + 1));
        assert!(value.cut && value.rows[0][0].chars().count() == LETTERS);
        assert!(table("a,\"open").cut, "the rest of the value is missing");
    }

    #[test]
    fn tables_are_known_by_their_name() {
        assert_eq!([separator("data/a.csv"), separator("B.TSV"), separator("csv"), separator("a.csv.txt")], [Some(','), Some('\t'), None, None]);
    }
}
