//! Colors for the code in replies.
//!
//! The Electron app colored code with TextMate grammars in the Pierre theme. This is no grammar
//! engine: a small tokenizer that knows comments, strings, numbers, keywords and the usual shapes
//! of names, which is what the code in replies mostly holds. Its colors are that theme's
//! (`@pierre/theme` 1.1.0, MIT: see `assets/licenses/pierre-theme.txt`).

use iced::Color;

mod prose;

/// What a run of code is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Comment,
    String,
    /// `\n` inside a string.
    Escape,
    /// Numbers, and the constants a language is born with (`true`, `null`).
    Number,
    /// Other constants: CSS values, command options.
    Constant,
    Keyword,
    /// Words that declare (`function`, `const`, `class`) and the names of types.
    Type,
    Function,
    Variable,
    /// A name bound by `const`, or one all in capitals.
    Definition,
    Parameter,
    Punctuation,
    Operator,
    /// A tag in markup, a key in JSON or YAML.
    Tag,
    Attribute,
    Decorator,
}

/// The color of a kind of code: the Pierre theme's dark or light one. `plain` is the text color.
pub fn ink(kind: Kind, dark: bool, plain: Color) -> Color {
    let hex = |d: u32, l: u32| {
        let v = if dark { d } else { l };
        Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8)
    };
    match kind {
        Kind::Plain => plain,
        Kind::Comment => hex(0x737373, 0x737373),
        Kind::String => hex(0x5ecc71, 0x199f43),
        Kind::Escape => hex(0x61d5c0, 0x16a994),
        Kind::Number => hex(0x68cdf2, 0x1ca1c7),
        Kind::Constant => hex(0xffd452, 0xd5a910),
        Kind::Keyword => hex(0xff678d, 0xd32a61),
        Kind::Type => hex(0xd568ea, 0xa631be),
        Kind::Function => hex(0x9d6afb, 0x693acf),
        Kind::Variable => hex(0xffa359, 0xd47628),
        Kind::Definition => hex(0xffab16, 0xd5901c),
        Kind::Parameter => hex(0xa3a3a3, 0x636363),
        Kind::Punctuation => hex(0x636363, 0x636363),
        Kind::Operator => hex(0x08c0ef, 0x08c0ef),
        Kind::Tag => hex(0xff855e, 0xd5512f),
        Kind::Attribute => hex(0x60d199, 0x18a46c),
        Kind::Decorator => hex(0x69b1ff, 0x1a85d4),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    /// Words, strings and numbers, with `//` and `/* */` comments.
    Slash,
    /// The same with `#` comments.
    Hash,
    /// The same with `--` comments.
    Dash,
    Markup,
    Markdown,
    Css,
    Diff,
    /// Nothing to tell apart.
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dialect {
    Js,
    Rust,
    Python,
    Shell,
    Json,
    Yaml,
    Toml,
    Sql,
    Other,
}

struct Lang {
    family: Family,
    dialect: Dialect,
    /// Words of control and modifiers.
    keywords: &'static [&'static str],
    /// Words that declare something.
    declares: &'static [&'static str],
    /// The types and functions a language is born with.
    types: &'static [&'static str],
}

const CONSTANTS: &[&str] = &["true", "false", "null", "undefined", "NaN", "Infinity", "None", "True", "False", "nil", "NULL", "nullptr"];
const JS_KEYWORDS: &[&str] = &[
    "export", "import", "from", "as", "default", "async", "await", "return", "if", "else", "for", "while", "do", "switch", "case", "break", "continue", "try", "catch", "finally", "throw", "new", "delete", "typeof", "instanceof",
    "in", "of", "yield", "static", "public", "private", "protected", "readonly", "abstract", "declare", "extends", "implements", "get", "set", "satisfies", "keyof", "infer", "is", "debugger", "with",
];
const JS_DECLARES: &[&str] = &["function", "const", "let", "var", "class", "interface", "type", "enum", "namespace"];
const JS_TYPES: &[&str] = &["string", "number", "boolean", "any", "unknown", "never", "void", "object", "symbol", "bigint"];
const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "continue", "crate", "dyn", "else", "extern", "fn", "for", "if", "in", "loop", "match", "move", "mut", "pub", "ref", "return", "super", "unsafe", "use", "where", "while", "yield",
];
const RUST_DECLARES: &[&str] = &["let", "struct", "enum", "trait", "impl", "type", "mod", "union", "const", "static"];
const RUST_TYPES: &[&str] = &["i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32", "f64", "bool", "char", "str"];
const PY_KEYWORDS: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "continue", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try",
    "while", "with", "yield", "match", "case",
];
const PY_DECLARES: &[&str] = &["def", "class"];
const PY_TYPES: &[&str] = &["int", "float", "str", "bool", "list", "dict", "set", "tuple", "bytes", "object"];
const GO_KEYWORDS: &[&str] = &["break", "case", "chan", "continue", "default", "defer", "else", "fallthrough", "for", "go", "goto", "if", "import", "package", "range", "return", "select", "switch"];
const GO_DECLARES: &[&str] = &["func", "var", "const", "type", "struct", "interface", "map"];
const GO_TYPES: &[&str] = &["string", "int", "int8", "int16", "int32", "int64", "uint", "uint8", "uint16", "uint32", "uint64", "float32", "float64", "bool", "byte", "rune", "error", "any"];
const C_KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "break", "case", "catch", "continue", "default", "defer", "do", "else", "export", "extends", "final", "finally", "for", "foreach", "from", "goto", "guard", "if", "implements", "import", "in",
    "inline", "instanceof", "internal", "is", "new", "operator", "out", "override", "package", "private", "protected", "public", "readonly", "ref", "return", "sealed", "sizeof", "static", "switch", "synchronized", "throw", "throws",
    "try", "typeof", "unsafe", "using", "virtual", "volatile", "when", "where", "while", "with", "yield", "namespace", "template", "typename", "friend", "constexpr", "noexcept", "explicit", "mutable", "extern", "include", "define",
    "ifdef", "ifndef", "endif", "pragma", "delete", "echo", "use", "require",
];
const C_DECLARES: &[&str] = &["class", "struct", "enum", "interface", "union", "typedef", "fun", "func", "function", "val", "var", "let", "const", "def", "trait", "object", "record", "protocol", "extension"];
const C_TYPES: &[&str] = &["void", "int", "long", "short", "char", "float", "double", "bool", "boolean", "byte", "unsigned", "signed", "auto", "string", "size_t"];
const SH_KEYWORDS: &[&str] = &["if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until", "case", "esac", "function", "select", "time", "return", "exit", "break", "continue"];
const SH_BUILTINS: &[&str] = &["echo", "cd", "export", "source", "eval", "exec", "set", "unset", "printf", "read", "pwd", "kill", "test", "local", "declare", "readonly", "alias", "trap", "shift", "wait", "type", "let"];
const SQL_KEYWORDS: &[&str] = &[
    "select", "from", "where", "insert", "into", "values", "update", "set", "delete", "create", "table", "alter", "drop", "index", "view", "join", "left", "right", "inner", "outer", "full", "cross", "on", "group", "by", "order", "having",
    "limit", "offset", "union", "all", "distinct", "as", "and", "or", "not", "is", "in", "like", "between", "exists", "case", "when", "then", "else", "end", "primary", "key", "foreign", "references", "default", "constraint", "begin",
    "commit", "rollback", "with", "returning", "unique", "if", "add", "column", "asc", "desc", "database", "schema", "function", "trigger", "returns", "language", "explain", "analyze", "grant", "to",
];
const SQL_TYPES: &[&str] = &["int", "integer", "bigint", "smallint", "text", "varchar", "char", "boolean", "date", "time", "timestamp", "timestamptz", "numeric", "decimal", "real", "float", "double", "uuid", "json", "jsonb", "serial", "bytea"];
const YAML_CONSTANTS: &[&str] = &["true", "false", "null", "yes", "no", "on", "off", "~"];

impl Lang {
    fn of(id: &str) -> Lang {
        fn lang(family: Family, dialect: Dialect, keywords: &'static [&'static str], declares: &'static [&'static str], types: &'static [&'static str]) -> Lang {
            Lang { family, dialect, keywords, declares, types }
        }
        use Dialect as D;
        use Family as F;
        match id.trim().to_ascii_lowercase().as_str() {
            "js" | "jsx" | "ts" | "tsx" | "javascript" | "typescript" | "mjs" | "cjs" | "mts" | "cts" => lang(F::Slash, D::Js, JS_KEYWORDS, JS_DECLARES, JS_TYPES),
            "rs" | "rust" => lang(F::Slash, D::Rust, RUST_KEYWORDS, RUST_DECLARES, RUST_TYPES),
            "py" | "python" | "python3" | "pyi" => lang(F::Hash, D::Python, PY_KEYWORDS, PY_DECLARES, PY_TYPES),
            "go" | "golang" => lang(F::Slash, D::Other, GO_KEYWORDS, GO_DECLARES, GO_TYPES),
            "c" | "h" | "cpp" | "c++" | "cc" | "hpp" | "cxx" | "java" | "kotlin" | "kt" | "cs" | "csharp" | "c#" | "swift" | "php" | "dart" | "scala" | "zig" | "objc" | "groovy" | "gradle" | "proto" | "glsl" | "wgsl" => {
                lang(F::Slash, D::Other, C_KEYWORDS, C_DECLARES, C_TYPES)
            }
            "sh" | "bash" | "zsh" | "fish" | "shell" | "shellscript" | "console" | "powershell" | "pwsh" | "ps1" | "bat" | "cmd" | "dockerfile" | "docker" | "makefile" | "make" => lang(F::Hash, D::Shell, SH_KEYWORDS, &[], SH_BUILTINS),
            "json" | "jsonc" | "json5" | "jsonl" => lang(F::Slash, D::Json, &[], &[], &[]),
            "yaml" | "yml" => lang(F::Hash, D::Yaml, &[], &[], &[]),
            "toml" | "ini" | "conf" | "cfg" | "properties" | "env" | "dotenv" => lang(F::Hash, D::Toml, &[], &[], &[]),
            "sql" | "postgres" | "postgresql" | "mysql" | "sqlite" | "plsql" => lang(F::Dash, D::Sql, SQL_KEYWORDS, &[], SQL_TYPES),
            "lua" | "haskell" | "hs" | "elm" | "ada" => lang(F::Dash, D::Other, C_KEYWORDS, C_DECLARES, C_TYPES),
            "rb" | "ruby" | "perl" | "pl" | "r" | "elixir" | "ex" | "exs" | "nim" | "julia" | "jl" | "tcl" | "nix" | "graphql" | "gql" | "terraform" | "tf" | "hcl" => lang(F::Hash, D::Other, C_KEYWORDS, C_DECLARES, C_TYPES),
            "html" | "xml" | "svg" | "vue" | "svelte" | "astro" | "xhtml" | "htm" | "plist" | "xaml" => lang(F::Markup, D::Other, &[], &[], &[]),
            "md" | "markdown" | "mdx" | "mdc" => lang(F::Markdown, D::Other, &[], &[], &[]),
            "css" | "scss" | "less" | "sass" | "postcss" => lang(F::Css, D::Other, &[], &[], &[]),
            "diff" | "patch" => lang(F::Diff, D::Other, &[], &[], &[]),
            _ => lang(F::Text, D::Other, &[], &[], &[]),
        }
    }

    fn has(&self, list: &[&str], word: &str) -> bool {
        if self.dialect == Dialect::Sql { list.iter().any(|k| k.eq_ignore_ascii_case(word)) } else { list.contains(&word) }
    }

    /// Cuts a line of it into runs. Markdown is read by `prose.rs`.
    fn line(&self, line: &str, carry: &mut Carry, runs: &mut Runs) {
        match self.family {
            Family::Text | Family::Markdown => runs.push((0, line.len(), Kind::Plain)),
            Family::Diff => runs.push((0, line.len(), diff_line(line))),
            Family::Markup => markup(line, carry, runs),
            Family::Css => css(line, carry, runs),
            _ => words(self, line, carry, runs),
        }
    }

    /// Plain names are variables in the grammar, so they take a color; elsewhere they stay plain.
    fn names(&self) -> bool {
        matches!(self.dialect, Dialect::Js | Dialect::Rust)
    }
}

/// What a line leaves open for the next.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Carry {
    /// Inside a block comment.
    comment: bool,
    /// Inside a string that runs over lines: its quote, and whether it takes three to close.
    string: Option<(u8, bool)>,
    /// Markup: inside a tag's angle brackets. CSS: inside braces.
    inside: usize,
    /// Open parentheses.
    parens: usize,
    /// The parameters of a declared function run until the parentheses are back to this many.
    params: Option<usize>,
}

type Runs = Vec<(usize, usize, Kind)>;

/// What stands after the marks a code block starts with: its language, and the name of the file it
/// is from, where one is given (`extractFenceTitle`): ` ```ts title="queue.ts" `, ` ```ts src/queue.ts `.
pub fn fence(info: &str) -> (&str, Option<&str>) {
    let info = info.trim();
    let language = info.split([' ', '\t', ',', '{', ':']).next().unwrap_or_default();
    let more = info.split_once(char::is_whitespace).map_or("", |(_, more)| more);
    let named = |word: &str| {
        let good = |c: char| c.is_alphanumeric() || matches!(c, '_' | '@' | '.' | '/' | '-');
        let ending = word.rsplit_once('.').map_or("", |(_, ending)| ending);
        word.starts_with(|c: char| good(c) && !matches!(c, '.' | '/' | '-')) && word.chars().all(good) && !ending.is_empty() && ending.chars().all(|c| c.is_ascii_alphanumeric())
    };
    (language, attribute(more).or_else(|| more.split_whitespace().find(|word| named(word))))
}

/// The value of `title=`, `file=` or `filename=`, with or without quotes around it.
fn attribute(more: &str) -> Option<&str> {
    let mut from = 0;
    while let Some(at) = more[from..].find('=').map(|at| from + at) {
        from = at + 1;
        let word = more[..at].rsplit(char::is_whitespace).next().unwrap_or_default();
        if !["title", "file", "filename"].iter().any(|known| word.eq_ignore_ascii_case(known)) {
            continue;
        }
        let value = &more[from..];
        let quoted = value.chars().next().filter(|c| matches!(c, '"' | '\'')).and_then(|quote| value[1..].split_once(quote)).map(|(inside, _)| inside);
        return quoted.or_else(|| value.split_whitespace().next()).filter(|value| !value.is_empty());
    }
    None
}

/// The language of a file, by its name: something [`lines`] knows, or a word that it does not.
pub fn language_of(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name {
        "Cargo.lock" | "poetry.lock" | "uv.lock" | ".gitconfig" | ".editorconfig" | ".npmrc" => "toml",
        "pubspec.lock" => "yaml",
        "composer.lock" | ".babelrc" | ".eslintrc" | ".prettierrc" => "json",
        ".bashrc" | ".bash_profile" | ".profile" | ".zshrc" | ".envrc" => "sh",
        "Gemfile" | "Rakefile" | "Podfile" | "Vagrantfile" => "ruby",
        "Jenkinsfile" => "groovy",
        _ if name.starts_with(".env") => "env",
        _ if name.starts_with("Dockerfile") => "dockerfile",
        // Without an ending the name itself: `Makefile`.
        _ => name.rsplit('.').next().unwrap_or(name),
    }
}

/// The lines of `code`, each cut into runs of one kind. Every byte of a line is in one run.
pub fn lines<'a>(language: &str, code: &'a str) -> Vec<Vec<(&'a str, Kind)>> {
    let lang = Lang::of(language);
    let mut carry = Carry::default();
    let prose = lang.family == Family::Markdown;
    let mut block = if prose { prose::front(code) } else { None };
    code.lines()
        .enumerate()
        .map(|(i, line)| {
            let mut runs = Runs::new();
            if prose { prose::line(line, i == 0, &mut block, &mut carry, &mut runs) } else { lang.line(line, &mut carry, &mut runs) }
            // Neighbours of one kind become one run; white space joins what is before it.
            let mut out: Vec<(usize, usize, Kind)> = Vec::new();
            for (from, to, kind) in runs {
                if to <= from {
                    continue;
                }
                let blank = line.as_bytes()[from..to].iter().all(|c| *c == b' ' || *c == b'\t');
                match out.last_mut() {
                    Some(last) if last.1 == from && (last.2 == kind || blank) => last.1 = to,
                    _ => out.push((from, to, kind)),
                }
            }
            out.into_iter().map(|(from, to, kind)| (&line[from..to], kind)).collect()
        })
        .collect()
}

fn diff_line(line: &str) -> Kind {
    match line.as_bytes().first() {
        _ if line.starts_with("+++") || line.starts_with("---") || line.starts_with("diff ") || line.starts_with("index ") => Kind::Function,
        Some(b'+') => Kind::String,
        Some(b'-') => Kind::Tag,
        Some(b'@') => Kind::Definition,
        _ => Kind::Plain,
    }
}

fn find(b: &[u8], from: usize, what: &[u8]) -> Option<usize> {
    if from >= b.len() {
        return None;
    }
    b[from..].windows(what.len()).position(|w| w == what).map(|p| p + from)
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

/// The end of the number that starts at `i`: `0x1f`, `1_000`, `1.5e-3`, `12px`, `2u8`.
fn number_end(b: &[u8], start: usize) -> usize {
    let hex = b.len() > start + 1 && b[start] == b'0' && matches!(b[start + 1], b'x' | b'X');
    let mut i = start;
    while i < b.len() {
        let c = b[i];
        let digit_after = i + 1 < b.len() && b[i + 1].is_ascii_digit();
        let more = c.is_ascii_alphanumeric() || c == b'_' || (c == b'.' && digit_after) || ((c == b'+' || c == b'-') && !hex && i > start && matches!(b[i - 1], b'e' | b'E') && digit_after);
        if !more {
            break;
        }
        i += 1;
    }
    i
}

/// A string's body from `i`, in a run that began at `from`: up to and with its closing quote.
/// Returns where it ends and whether it closed on this line.
fn string_body(b: &[u8], from: usize, mut i: usize, quote: u8, triple: bool, escapes: bool, template: bool, runs: &mut Runs) -> (usize, bool) {
    let mut from = from;
    let n = b.len();
    while i < n {
        let c = b[i];
        if escapes && c == b'\\' && i + 1 < n {
            runs.push((from, i, Kind::String));
            let mut j = i + 2;
            while j < n && b[j] & 0xC0 == 0x80 {
                j += 1;
            }
            runs.push((i, j, Kind::Escape));
            from = j;
            i = j;
        } else if template && c == b'$' && i + 1 < n && b[i + 1] == b'{' {
            // `${name}` in a template: the name is code again.
            runs.push((from, i, Kind::String));
            let close = find(b, i + 2, b"}").unwrap_or(n);
            runs.push((i, i + 2, Kind::Keyword));
            runs.push((i + 2, close, Kind::Variable));
            let end = (close + 1).min(n);
            runs.push((close, end, Kind::Keyword));
            from = end;
            i = end;
        } else if c == quote && (!triple || (i + 2 < n && b[i + 1] == quote && b[i + 2] == quote)) {
            let end = i + if triple { 3 } else { 1 };
            runs.push((from, end, Kind::String));
            return (end, true);
        } else {
            i += 1;
        }
    }
    runs.push((from, n, Kind::String));
    (n, false)
}

/// The role the next name takes, from the word before it.
#[derive(Clone, Copy, PartialEq)]
enum Next {
    Any,
    /// After `function`, `fn`, `def`: the function's name, then its parameters.
    Function,
    /// After `class`, `struct`, `new`, `extends`: a type's name.
    Type,
}

/// Code of the families that are words, strings and numbers.
fn words(lang: &Lang, line: &str, carry: &mut Carry, runs: &mut Runs) {
    let b = line.as_bytes();
    let n = b.len();
    let d = lang.dialect;
    let mut i = 0;
    let escapes = |quote: u8| !(d == Dialect::Shell && quote == b'\'');
    if carry.comment {
        let end = find(b, 0, b"*/").map(|p| p + 2);
        runs.push((0, end.unwrap_or(n), Kind::Comment));
        carry.comment = end.is_none();
        i = end.unwrap_or(n);
    } else if let Some((quote, triple)) = carry.string {
        let (end, closed) = string_body(b, 0, 0, quote, triple, escapes(quote), quote == b'`' && d == Dialect::Js, runs);
        if closed {
            carry.string = None;
        }
        i = end;
    }
    let mut next = Next::Any;
    // After `const`: the names it binds, until `=`.
    let mut binds = false;
    // After a `:` among parameters: a type, until the next comma.
    let mut typed = false;
    // The last byte that was not white space, and whether a function's name was just read.
    let mut last = b' ';
    let mut named = false;
    // YAML and TOML: a key leads the line.
    if matches!(d, Dialect::Yaml | Dialect::Toml) && i == 0 {
        i = key(d, b, runs);
        if d == Dialect::Yaml && scalar(b, i, runs) {
            return;
        }
    }
    while i < n {
        let c = b[i];
        if c == b' ' || c == b'\t' {
            let from = i;
            while i < n && (b[i] == b' ' || b[i] == b'\t') {
                i += 1;
            }
            runs.push((from, i, Kind::Plain));
            continue;
        }
        let two = |a: u8, z: u8| c == a && i + 1 < n && b[i + 1] == z;
        // Comments.
        let spaced = i == 0 || matches!(b[i - 1], b' ' | b'\t');
        let line_comment = match lang.family {
            Family::Slash => two(b'/', b'/'),
            Family::Hash => c == b'#' && (spaced || d == Dialect::Python || matches!(b[i - 1], b';' | b'(' | b'{' | b'[' | b',' | b')' | b'}')),
            Family::Dash => two(b'-', b'-'),
            _ => false,
        };
        if line_comment {
            runs.push((i, n, Kind::Comment));
            return;
        }
        if two(b'/', b'*') && lang.family != Family::Hash {
            let end = find(b, i + 2, b"*/").map(|p| p + 2);
            runs.push((i, end.unwrap_or(n), Kind::Comment));
            carry.comment = end.is_none();
            i = end.unwrap_or(n);
            continue;
        }
        // Strings. In Rust a quote may open a lifetime instead.
        if c == b'"' || c == b'\'' || (c == b'`' && lang.family == Family::Slash) {
            if d == Dialect::Rust && c == b'\'' {
                let closes = (i + 2 < n && b[i + 2] == b'\'') || (i + 1 < n && b[i + 1] == b'\\');
                if !closes {
                    let from = i;
                    i += 1;
                    while i < n && is_word(b[i]) {
                        i += 1;
                    }
                    runs.push((from, i, Kind::Definition));
                    last = b'a';
                    continue;
                }
            }
            let triple = d == Dialect::Python && i + 2 < n && b[i + 1] == c && b[i + 2] == c;
            let body = i + if triple { 3 } else { 1 };
            let mark = runs.len();
            let (end, closed) = string_body(b, i, body, c, triple, escapes(c), c == b'`' && d == Dialect::Js, runs);
            if !closed && (triple || c == b'`' || (c == b'"' && matches!(d, Dialect::Rust | Dialect::Shell)) || (c == b'\'' && d == Dialect::Shell)) {
                carry.string = Some((c, triple));
            }
            // A JSON string before a colon is a key.
            if d == Dialect::Json && b[end..].iter().find(|x| **x != b' ' && **x != b'\t') == Some(&b':') {
                for run in &mut runs[mark..] {
                    run.2 = Kind::Tag;
                }
            }
            i = end;
            last = b'"';
            continue;
        }
        // Numbers.
        if c.is_ascii_digit() || (c == b'.' && i + 1 < n && b[i + 1].is_ascii_digit() && !is_word(last)) {
            let end = number_end(b, i);
            runs.push((i, end, Kind::Number));
            i = end;
            last = b'0';
            continue;
        }
        // Shell: `$name`, `${name}`, and options.
        if d == Dialect::Shell && c == b'$' && i + 1 < n {
            let from = i;
            i += 1;
            if b[i] == b'{' {
                i = find(b, i, b"}").map_or(n, |p| p + 1);
            } else if is_word(b[i]) {
                while i < n && is_word(b[i]) {
                    i += 1;
                }
            } else if matches!(b[i], b'@' | b'?' | b'#' | b'*' | b'!' | b'$') {
                i += 1;
            }
            runs.push((from, i, Kind::Variable));
            last = b'a';
            continue;
        }
        if d == Dialect::Shell && c == b'-' && spaced && i + 1 < n && (b[i + 1].is_ascii_alphabetic() || b[i + 1] == b'-') {
            let from = i;
            while i < n && (is_word(b[i]) || b[i] == b'-') {
                i += 1;
            }
            runs.push((from, i, Kind::Constant));
            last = b'a';
            continue;
        }
        // Decorators.
        if c == b'@' && i + 1 < n && (b[i + 1].is_ascii_alphabetic() || b[i + 1] == b'_') && !is_word(last) && d != Dialect::Shell {
            let from = i;
            i += 1;
            while i < n && (is_word(b[i]) || b[i] == b'.') {
                i += 1;
            }
            runs.push((from, i, Kind::Decorator));
            last = b'a';
            continue;
        }
        // Words.
        if is_word(c) || (c == b'$' && d == Dialect::Js) {
            let from = i;
            while i < n && (is_word(b[i]) || (b[i] == b'$' && d == Dialect::Js) || (b[i] == b'-' && d == Dialect::Shell && i + 1 < n && is_word(b[i + 1]))) {
                i += 1;
            }
            let word = &line[from..i];
            // A Rust macro takes its `!` along.
            let macro_call = d == Dialect::Rust && i < n && b[i] == b'!' && i + 1 < n && matches!(b[i + 1], b'(' | b'[' | b'{');
            let called = (i < n && b[i] == b'(') || macro_call;
            let capital = word.as_bytes()[0].is_ascii_uppercase();
            let shouting = capital && word.len() > 1 && word.bytes().all(|x| x.is_ascii_uppercase() || x.is_ascii_digit() || x == b'_');
            let after_dot = last == b'.';
            let kind = if after_dot && !lang.has(lang.keywords, word) {
                if called {
                    Kind::Function
                } else if lang.names() {
                    Kind::Variable
                } else {
                    Kind::Plain
                }
            } else if CONSTANTS.contains(&word) && d != Dialect::Shell {
                if d == Dialect::Json { Kind::Operator } else { Kind::Number }
            } else if lang.has(lang.keywords, word) {
                binds = false;
                next = if matches!(word, "fn" | "new" | "extends" | "implements" | "instanceof") {
                    if word == "fn" { Next::Function } else { Next::Type }
                } else {
                    Next::Any
                };
                Kind::Keyword
            } else if lang.has(lang.declares, word) {
                next = match word {
                    "function" | "def" | "func" | "fun" => Next::Function,
                    "class" | "interface" | "struct" | "enum" | "trait" | "type" | "impl" | "namespace" | "union" | "object" | "record" | "protocol" | "extension" | "mod" => Next::Type,
                    _ => Next::Any,
                };
                binds = word == "const" && d == Dialect::Js;
                Kind::Type
            } else if next == Next::Function {
                next = Next::Any;
                named = true;
                Kind::Function
            } else if next == Next::Type {
                next = Next::Any;
                Kind::Type
            } else if d == Dialect::Shell && lang.has(lang.types, word) {
                if last == b' ' || matches!(last, b';' | b'|' | b'&' | b'(') { Kind::Function } else { Kind::Plain }
            } else if lang.has(lang.types, word) || (typed && d != Dialect::Python) {
                Kind::Type
            } else if matches!(word, "self" | "this" | "super" | "Self" | "cls") {
                Kind::Definition
            } else if called {
                Kind::Function
            } else if !typed && carry.params.is_some() && carry.params == Some(carry.parens.saturating_sub(1)) {
                Kind::Parameter
            } else if binds {
                Kind::Definition
            } else if shouting && d != Dialect::Sql {
                Kind::Definition
            } else if capital && !matches!(d, Dialect::Shell | Dialect::Sql | Dialect::Toml | Dialect::Yaml) {
                Kind::Type
            } else if lang.names() {
                Kind::Variable
            } else {
                Kind::Plain
            };
            if macro_call {
                i += 1;
            }
            runs.push((from, i, kind));
            last = b'a';
            continue;
        }
        // Punctuation and operators.
        let from = i;
        i += 1;
        while i < n && b[i] & 0xC0 == 0x80 {
            i += 1;
        }
        let kind = match c {
            b'(' => {
                if named {
                    carry.params = Some(carry.parens);
                }
                carry.parens += 1;
                Kind::Punctuation
            }
            b')' => {
                carry.parens = carry.parens.saturating_sub(1);
                if carry.params == Some(carry.parens) {
                    carry.params = None;
                    typed = false;
                }
                Kind::Punctuation
            }
            b':' => {
                if carry.params.is_some() || binds {
                    typed = true;
                    binds = false;
                }
                Kind::Punctuation
            }
            b',' => {
                typed = false;
                Kind::Punctuation
            }
            b'=' if d == Dialect::Js && i < n && b[i] == b'>' => {
                // `=>` declares a function.
                i += 1;
                binds = false;
                typed = false;
                Kind::Type
            }
            b'=' => {
                binds = false;
                typed = false;
                Kind::Operator
            }
            b';' => {
                binds = false;
                Kind::Punctuation
            }
            b'{' | b'}' | b'[' | b']' | b'.' | b'\\' | b'#' | b'@' | b'`' => Kind::Punctuation,
            b'+' | b'-' | b'*' | b'/' | b'%' | b'<' | b'>' | b'!' | b'&' | b'|' | b'^' | b'~' | b'?' => Kind::Operator,
            _ => Kind::Plain,
        };
        if !matches!(c, b'<' | b'>' | b',' | b':') {
            named = false;
        }
        runs.push((from, i, kind));
        last = c;
    }
}

/// The key that leads a YAML or TOML line, with what stands before it. Returns where it ends.
fn key(d: Dialect, b: &[u8], runs: &mut Runs) -> usize {
    let n = b.len();
    let mut i = 0;
    while i < n && (b[i] == b' ' || b[i] == b'\t') {
        i += 1;
    }
    runs.push((0, i, Kind::Plain));
    if d == Dialect::Toml {
        if i < n && b[i] == b'[' {
            // `[section]`
            let end = b.iter().rposition(|c| *c == b']').map_or(n, |p| p + 1);
            runs.push((i, end, Kind::Type));
            return end;
        }
        let Some(eq) = find(b, i, b"=") else { return i };
        if b[i..eq].iter().any(|c| matches!(c, b'#' | b'"' | b'\'')) {
            return i;
        }
        let end = eq - b[i..eq].iter().rev().take_while(|c| **c == b' ').count();
        runs.push((i, end, Kind::Punctuation));
        return end;
    }
    // YAML: any number of `- `, then `key:`.
    while i + 1 < n && b[i] == b'-' && b[i + 1] == b' ' {
        runs.push((i, i + 1, Kind::Punctuation));
        runs.push((i + 1, i + 2, Kind::Plain));
        i += 2;
    }
    if i < n && matches!(b[i], b'"' | b'\'' | b'#' | b'{' | b'[' | b'&' | b'*' | b'|' | b'>') {
        return i;
    }
    let mut colon = None;
    let mut j = i;
    while j < n {
        if b[j] == b':' && (j + 1 == n || b[j + 1] == b' ') {
            colon = Some(j);
            break;
        }
        if b[j] == b'#' && j > 0 && b[j - 1] == b' ' {
            break;
        }
        j += 1;
    }
    match colon {
        Some(at) if at > i => {
            runs.push((i, at, Kind::Tag));
            runs.push((at, at + 1, Kind::Punctuation));
            at + 1
        }
        _ => i,
    }
}

/// A YAML value written without quotes, from `i` to the line's end or its comment: text is a
/// string, numbers and `true` are constants. False when the value is something else.
fn scalar(b: &[u8], i: usize, runs: &mut Runs) -> bool {
    let n = b.len();
    let mut from = i;
    while from < n && b[from] == b' ' {
        from += 1;
    }
    if from >= n {
        runs.push((i, n, Kind::Plain));
        return true;
    }
    if matches!(b[from], b'"' | b'\'' | b'[' | b'{' | b'#' | b'&' | b'*' | b'!' | b'|' | b'>') || (b[from] == b'-' && from + 1 == n) {
        return false;
    }
    let mut end = n;
    let mut j = from;
    while j + 1 < n {
        if b[j] == b' ' && b[j + 1] == b'#' {
            end = j;
            break;
        }
        j += 1;
    }
    let value = &b[from..end];
    let trimmed = value.len() - value.iter().rev().take_while(|c| **c == b' ').count();
    let word = std::str::from_utf8(&value[..trimmed]).unwrap_or("");
    let numeric = !word.is_empty() && word.bytes().all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'-' | b'+' | b'_' | b'e' | b'x')) && word.bytes().any(|c| c.is_ascii_digit());
    let kind = if numeric || YAML_CONSTANTS.contains(&word) { Kind::Number } else { Kind::String };
    runs.push((i, from, Kind::Plain));
    runs.push((from, from + trimmed, kind));
    runs.push((from + trimmed, end, Kind::Plain));
    if end < n {
        runs.push((end, end + 1, Kind::Plain));
        runs.push((end + 1, n, Kind::Comment));
    }
    true
}

/// HTML and XML: tags, their attributes and values, comments.
fn markup(line: &str, carry: &mut Carry, runs: &mut Runs) {
    let b = line.as_bytes();
    let n = b.len();
    let mut i = 0;
    if carry.comment {
        let end = find(b, 0, b"-->").map(|p| p + 3);
        runs.push((0, end.unwrap_or(n), Kind::Comment));
        carry.comment = end.is_none();
        i = end.unwrap_or(n);
    }
    while i < n {
        if carry.inside == 0 {
            // Text, up to the next tag.
            let open = find(b, i, b"<").unwrap_or(n);
            runs.push((i, open, Kind::Plain));
            i = open;
            if i >= n {
                break;
            }
            if b[i..].starts_with(b"<!--") {
                let end = find(b, i + 4, b"-->").map(|p| p + 3);
                runs.push((i, end.unwrap_or(n), Kind::Comment));
                carry.comment = end.is_none();
                i = end.unwrap_or(n);
                continue;
            }
            let from = i;
            i += 1;
            while i < n && matches!(b[i], b'/' | b'!' | b'?') {
                i += 1;
            }
            runs.push((from, i, Kind::Punctuation));
            let name = i;
            while i < n && (is_word(b[i]) || matches!(b[i], b'-' | b':' | b'.')) {
                i += 1;
            }
            runs.push((name, i, Kind::Tag));
            carry.inside = 1;
            continue;
        }
        let c = b[i];
        if c == b'>' {
            runs.push((i, i + 1, Kind::Punctuation));
            carry.inside = 0;
            i += 1;
        } else if c == b'"' || c == b'\'' {
            let end = find(b, i + 1, &[c]).map_or(n, |p| p + 1);
            runs.push((i, end, Kind::String));
            i = end;
        } else if is_word(c) || matches!(c, b'@' | b':') {
            let from = i;
            while i < n && (is_word(b[i]) || matches!(b[i], b'-' | b':' | b'.' | b'@')) {
                i += 1;
            }
            runs.push((from, i, Kind::Attribute));
        } else if c == b' ' || c == b'\t' {
            runs.push((i, i + 1, Kind::Plain));
            i += 1;
        } else {
            let from = i;
            i += 1;
            while i < n && b[i] & 0xC0 == 0x80 {
                i += 1;
            }
            runs.push((from, i, Kind::Punctuation));
        }
    }
}

/// CSS: selectors outside the braces, properties and their values inside.
fn css(line: &str, carry: &mut Carry, runs: &mut Runs) {
    let b = line.as_bytes();
    let n = b.len();
    let mut i = 0;
    if carry.comment {
        let end = find(b, 0, b"*/").map(|p| p + 2);
        runs.push((0, end.unwrap_or(n), Kind::Comment));
        carry.comment = end.is_none();
        i = end.unwrap_or(n);
    }
    // Outside braces everything is a selector; inside, what leads to another `{` is one too.
    let leads_to_block = |from: usize| b[from..].iter().find(|c| matches!(**c, b'{' | b';' | b'}')) == Some(&b'{');
    // After a property's colon: its value.
    let mut value = false;
    while i < n {
        let c = b[i];
        if c == b'/' && i + 1 < n && b[i + 1] == b'*' {
            let end = find(b, i + 2, b"*/").map(|p| p + 2);
            runs.push((i, end.unwrap_or(n), Kind::Comment));
            carry.comment = end.is_none();
            i = end.unwrap_or(n);
        } else if c == b'/' && i + 1 < n && b[i + 1] == b'/' {
            runs.push((i, n, Kind::Comment));
            return;
        } else if c == b'"' || c == b'\'' {
            let end = find(b, i + 1, &[c]).map_or(n, |p| p + 1);
            runs.push((i, end, Kind::String));
            i = end;
        } else if c == b'{' || c == b'}' {
            carry.inside = if c == b'{' { carry.inside + 1 } else { carry.inside.saturating_sub(1) };
            value = false;
            runs.push((i, i + 1, Kind::Punctuation));
            i += 1;
        } else if c == b';' {
            value = false;
            runs.push((i, i + 1, Kind::Punctuation));
            i += 1;
        } else if c.is_ascii_digit() || (c == b'.' && value && i + 1 < n && b[i + 1].is_ascii_digit()) {
            let mut end = number_end(b, i);
            if end < n && b[end] == b'%' {
                end += 1;
            }
            runs.push((i, end, Kind::Number));
            i = end;
        } else if is_word(c) || matches!(c, b'-' | b'.' | b'#' | b'@' | b'&') {
            let from = i;
            i += 1;
            while i < n && (is_word(b[i]) || b[i] == b'-') {
                i += 1;
            }
            let word = &line[from..i];
            let selector = carry.inside == 0 || leads_to_block(i);
            let kind = if c == b'@' {
                Kind::Keyword
            } else if word.starts_with("--") {
                Kind::Variable
            } else if i < n && b[i] == b'(' {
                Kind::Function
            } else if value && c == b'#' {
                Kind::Constant
            } else if value {
                Kind::Constant
            } else if selector {
                match c {
                    b'.' => Kind::Attribute,
                    b'#' => Kind::Function,
                    b'&' => Kind::Keyword,
                    _ => Kind::Tag,
                }
            } else {
                Kind::Operator
            };
            runs.push((from, i, kind));
        } else if c == b':' {
            if carry.inside == 0 || leads_to_block(i) {
                // `:hover`, `::before`
                let from = i;
                while i < n && b[i] == b':' {
                    i += 1;
                }
                while i < n && (is_word(b[i]) || b[i] == b'-') {
                    i += 1;
                }
                runs.push((from, i, Kind::Operator));
            } else {
                value = true;
                runs.push((i, i + 1, Kind::Punctuation));
                i += 1;
            }
        } else if c == b'!' {
            let from = i;
            i += 1;
            while i < n && is_word(b[i]) {
                i += 1;
            }
            runs.push((from, i, Kind::Keyword));
        } else {
            let from = i;
            i += 1;
            while i < n && b[i] & 0xC0 == 0x80 {
                i += 1;
            }
            runs.push((from, i, if c == b' ' || c == b'\t' { Kind::Plain } else { Kind::Punctuation }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Kind::*;
    use super::*;

    /// `String` here is the kind of code; this is the text.
    type Text = std::string::String;

    /// The runs of one line, without the white space that joins them.
    fn runs(language: &str, code: &str) -> Vec<(Text, Kind)> {
        lines(language, code).into_iter().flatten().map(|(s, k)| (s.trim().to_owned(), k)).filter(|(s, _)| !s.is_empty()).collect()
    }

    fn same(got: Vec<(Text, Kind)>, want: &[(&str, Kind)]) {
        let got: Vec<(&str, Kind)> = got.iter().map(|(s, k)| (s.as_str(), *k)).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn a_block_can_name_its_file() {
        for (info, language, file) in [
            ("ts", "ts", None),
            ("", "", None),
            ("ts title=\"src/my queue.ts\"", "ts", Some("src/my queue.ts")),
            ("ts showLines File='a.ts' x", "ts", Some("a.ts")),
            ("json filename=package.json", "json", Some("package.json")),
            ("rust src/main.rs", "rust", Some("src/main.rs")),
            ("rust {1,3} @scope/a-b.rs", "rust", Some("@scope/a-b.rs")),
            ("ts{1,3}", "ts", None),
            ("sh copy=no ./run.sh", "sh", None),
            ("ts subtitle=x.y", "ts", None),
            ("ts title=\"\"", "ts", None),
        ] {
            assert_eq!(fence(info), (language, file), "{info}");
        }
    }

    #[test]
    fn typescript_takes_the_colors_the_web_gave_it() {
        // Measured in the Electron app, token by token.
        let code = "export async function drain(queue: Edit[]) {\n  for (const edit of queue) await send(edit); // oldest first\n}\n";
        same(
            runs("ts", code),
            &[
                ("export async", Keyword),
                ("function", Type),
                ("drain", Function),
                ("(", Punctuation),
                ("queue", Parameter),
                (":", Punctuation),
                ("Edit", Type),
                ("[]) {", Punctuation),
                ("for", Keyword),
                ("(", Punctuation),
                ("const", Type),
                ("edit", Definition),
                ("of", Keyword),
                ("queue", Variable),
                (")", Punctuation),
                ("await", Keyword),
                ("send", Function),
                ("(", Punctuation),
                ("edit", Variable),
                (");", Punctuation),
                ("// oldest first", Comment),
                ("}", Punctuation),
            ],
        );
    }

    #[test]
    fn every_byte_of_a_line_is_kept() {
        let samples = [
            ("ts", "const s = `a ${b} c`; /* open\nstill */ let x = 'é\\n';"),
            ("rs", "fn main<'a>(x: &'a str) -> Vec<u8> { println!(\"{x}\\n\"); 'c' }"),
            ("py", "def f(a, b=1):\n    \"\"\"Doc\n    more\"\"\"\n    return a  # done"),
            ("sh", "FOO=bar npm run build --if-present \"$HOME/x\" | grep -v '^#'"),
            ("json", "{ \"name\": \"polaris\", \"n\": 1.5e3, \"ok\": true }"),
            ("yaml", "- name: test # note\n  run: cargo test\n  count: 3"),
            ("toml", "[package]\nname = \"polaris\"\nedition = 2024"),
            ("html", "<div class=\"a\" hidden>text <!-- note --></div>"),
            ("css", ".a:hover > b { color: #fff; margin: 0 auto !important; }"),
            ("md", "---\na: b\n---\n# é **b*\n- [x] `a\n| é | --- |\n> [a](b) <c> _d_ \\* http://e.f, ü\n```\n~~~\n"),
            ("sql", "SELECT id FROM edits WHERE at > 10 -- newest"),
            ("diff", "@@ -1 +1 @@\n-old\n+new\n same"),
            ("", "plain text ünïcode"),
        ];
        for (language, code) in samples {
            let got: Vec<Text> = lines(language, code).into_iter().map(|line| line.into_iter().map(|(s, _)| s).collect::<Text>()).collect();
            let want: Vec<Text> = code.lines().map(str::to_owned).collect();
            assert_eq!(got, want, "{language}");
        }
    }

    #[test]
    fn strings_and_comments_run_over_lines() {
        let got = lines("ts", "/* one\ntwo */ x\n`a\nb` y");
        assert_eq!(got[0], vec![("/* one", Comment)]);
        assert_eq!(got[1][0], ("two */ ", Comment));
        assert_eq!(got[2], vec![("`a", String)]);
        assert_eq!(got[3][0], ("b` ", String));
        let got = lines("py", "x = \"\"\"a\nb\"\"\"\ny");
        assert_eq!(got[1], vec![("b\"\"\"", String)]);
        assert_eq!(got[2], vec![("y", Plain)]);
    }

    #[test]
    fn each_family_knows_its_own_marks() {
        same(runs("rs", "let n: usize = v.len(); // count"), &[("let", Type), ("n", Variable), (":", Punctuation), ("usize", Type), ("=", Operator), ("v", Variable), (".", Punctuation), ("len", Function), ("();", Punctuation), ("// count", Comment)]);
        same(runs("py", "def area(w, h): return w * h  # px"), &[("def", Type), ("area", Function), ("(", Punctuation), ("w", Parameter), (",", Punctuation), ("h", Parameter), ("):", Punctuation), ("return", Keyword), ("w", Plain), ("*", Operator), ("h", Plain), ("# px", Comment)]);
        same(runs("sh", "echo \"$HOME\" --force # go"), &[("echo", Function), ("\"$HOME\"", String), ("--force", Constant), ("# go", Comment)]);
        same(runs("json", "{\"a\": \"b\", \"n\": 2, \"ok\": null}"), &[("{", Punctuation), ("\"a\"", Tag), (":", Punctuation), ("\"b\"", String), (",", Punctuation), ("\"n\"", Tag), (":", Punctuation), ("2", Number), (",", Punctuation), ("\"ok\"", Tag), (":", Punctuation), ("null", Operator), ("}", Punctuation)]);
        same(runs("yaml", "- run: cargo test # all"), &[("-", Punctuation), ("run", Tag), (":", Punctuation), ("cargo test", String), ("# all", Comment)]);
        same(runs("html", "<a href=\"x\">go</a>"), &[("<", Punctuation), ("a", Tag), ("href", Attribute), ("=", Punctuation), ("\"x\"", String), (">", Punctuation), ("go", Plain), ("</", Punctuation), ("a", Tag), (">", Punctuation)]);
        same(runs("css", ".card { color: red; }"), &[(".card", Attribute), ("{", Punctuation), ("color", Operator), (":", Punctuation), ("red", Constant), ("; }", Punctuation)]);
        same(runs("sql", "select 1 -- one"), &[("select", Keyword), ("1", Number), ("-- one", Comment)]);
        same(runs("diff", "+added\n-gone"), &[("+added", String), ("-gone", Tag)]);
        // A language this does not know stays as it is.
        same(runs("brainfuck", "+++ // not a comment"), &[("+++ // not a comment", Plain)]);
    }

    #[test]
    fn colors_follow_the_theme() {
        let plain = Color::WHITE;
        assert_eq!(ink(Keyword, true, plain), Color::from_rgb8(0xff, 0x67, 0x8d));
        assert_eq!(ink(Keyword, false, plain), Color::from_rgb8(0xd3, 0x2a, 0x61));
        assert_eq!(ink(Plain, true, plain), plain);
    }
}
