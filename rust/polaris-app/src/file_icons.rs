//! The icon of a file, by what kind of file it is (`pierre-icons.ts` and `PierreEntryIcon.tsx` in the
//! Electron app).
//!
//! The drawings, which files they are for and their colors are those of `@pierre/trees`
//! 1.0.0-beta.4 (Apache-2.0: `assets/licenses/pierre-trees.txt`, `assets/files/NOTICE.md`).

use crate::icons::{self, Vector};
use crate::theme::Tokens;
use iced::Color;
use std::collections::HashMap;
use std::sync::LazyLock;

struct Kind {
    /// Its color on a light page and on a dark one.
    inks: [u32; 2],
    drawing: &'static [u8],
    /// The drawing has colors of its own besides.
    colored: bool,
    /// The files it is for: by their whole name, or by how that ends after a dot. In small letters.
    names: &'static [&'static str],
    endings: &'static [&'static str],
}

macro_rules! kinds {
    ($($file:literal $light:literal $dark:literal $names:expr, $endings:expr;)*) => {
        &[$({
            const DRAWING: &[u8] = include_bytes!(concat!("../assets/files/", $file, ".svg"));
            Kind { inks: [$light, $dark], drawing: DRAWING, colored: colored(DRAWING), names: &$names, endings: &$endings }
        }),*]
    };
}

/// Whether a color stands in the drawing: `fill="#f9ad00"`.
const fn colored(drawing: &[u8]) -> bool {
    let mut i = 1;
    while i < drawing.len() {
        if drawing[i] == b'#' && drawing[i - 1] == b'"' {
            return true;
        }
        i += 1;
    }
    false
}

/// The first one is for every file that no other is for.
static KINDS: &[Kind] = kinds! {
    "default" 0x84848a 0xadadb1 [], [];
    "agents" 0x84848a 0xadadb1 ["agents.md"], [];
    "astro" 0xa631be 0xd568ea [], ["astro"];
    "babel" 0xd5a910 0xffd452 [".babelrc", ".babelrc.json", "babel.config.cjs", "babel.config.js", "babel.config.json", "babel.config.mjs"], [];
    "bash" 0x199f43 0x5ecc71 [".bash_profile", ".bashrc", ".zprofile", ".zshenv", ".zshrc"], ["bash", "csh", "fish", "ksh", "sh", "zsh"];
    "biome" 0x1a85d4 0x69b1ff ["biome.json", "biome.jsonc"], [];
    "bootstrap" 0x693acf 0x9d6afb ["bootstrap.bundle.js", "bootstrap.bundle.min.js", "bootstrap.css", "bootstrap.js", "bootstrap.min.css", "bootstrap.min.js"], [];
    "browserslist" 0xd5a910 0xffd452 [".browserslistrc"], [];
    "bun" 0x594c5b 0x79697b ["bun.lock", "bun.lockb", "bunfig.toml"], [];
    "c" 0x1a85d4 0x69b1ff [], ["c", "h"];
    "claude" 0xd47628 0xffa359 ["claude.md"], [];
    "cpp" 0x1a85d4 0x69b1ff [], ["cc", "cpp", "cxx", "hh", "hpp", "hxx", "inl", "mm"];
    "css" 0x693acf 0x9d6afb [], ["css", "less", "postcss", "styl"];
    "database" 0xa631be 0xd568ea [], ["db", "sql", "sqlite", "sqlite3"];
    "docker" 0x1a85d4 0x69b1ff [".dockerignore", "compose.yaml", "compose.yml", "docker-compose.override.yml", "docker-compose.yaml", "docker-compose.yml", "dockerfile"], [];
    "eslint" 0x693acf 0x9d6afb [".eslintignore", ".eslintrc", ".eslintrc.cjs", ".eslintrc.js", ".eslintrc.json", ".eslintrc.yaml", ".eslintrc.yml", "eslint.config.cjs", "eslint.config.js", "eslint.config.mjs", "eslint.config.mts", "eslint.config.ts"], [];
    "font" 0x84848a 0xadadb1 [], ["eot", "otf", "ttf", "woff", "woff2"];
    "git" 0xff8c5b 0xd5512f [".gitattributes", ".gitignore", ".gitkeep", ".gitmodules"], [];
    "go" 0x1ca1c7 0x68cdf2 [], ["go"];
    "graphql" 0xd32a61 0xff678d [], ["gql", "graphql"];
    "html" 0xd47628 0xffa359 [], ["htm", "html", "xhtml"];
    "image" 0xd32a61 0xff678d [], ["avif", "bmp", "gif", "icns", "ico", "jpeg", "jpg", "png", "tif", "tiff", "webp"];
    "javascript" 0xd5a910 0xffd452 [], ["cjs", "js", "mjs"];
    "json" 0xd47628 0xffa359 [], ["json", "json5", "jsonc", "jsonl"];
    "markdown" 0x199f43 0x5ecc71 ["readme.md"], ["markdown", "md", "mdx", "mdx.tsx"];
    "mcp" 0x17a5af 0x64d1db [], ["mcp"];
    "nextjs" 0x84848a 0xadadb1 ["next.config.js", "next.config.mjs", "next.config.mts", "next.config.ts"], [];
    "npm" 0xd52c36 0xff6762 ["package.json"], [];
    "oxc" 0x1ca1c7 0x68cdf2 [".oxlintrc.json"], [];
    "pnpm" 0x84848a 0xadadb1 ["pnpm-lock.yaml", "pnpm-workspace.yaml"], [];
    "postcss" 0xd52c36 0xff6762 [".postcssrc", ".postcssrc.json", ".postcssrc.yaml", ".postcssrc.yml", "postcss.config.cjs", "postcss.config.js", "postcss.config.mjs", "postcss.config.ts"], [];
    "prettier" 0x17a5af 0x64d1db [".prettierignore", ".prettierrc", ".prettierrc.cjs", ".prettierrc.js", ".prettierrc.json", ".prettierrc.mjs", ".prettierrc.toml", ".prettierrc.yaml", ".prettierrc.yml", "prettier.config.cjs", "prettier.config.js", "prettier.config.mjs"], [];
    "python" 0x1a85d4 0x69b1ff [], ["py", "pyi", "pyw", "pyx"];
    "react" 0x1ca1c7 0x68cdf2 [], ["jsx", "tsx"];
    "ruby" 0xd52c36 0xff6762 ["gemfile", "rakefile"], ["erb", "gemspec", "rake", "rb"];
    "rust" 0xd47628 0xffa359 [], ["rs"];
    "sass" 0xd32a61 0xff678d [], ["sass", "scss"];
    "stylelint" 0x84848a 0xadadb1 [".stylelintignore", ".stylelintrc", ".stylelintrc.cjs", ".stylelintrc.js", ".stylelintrc.json", ".stylelintrc.mjs", ".stylelintrc.yaml", ".stylelintrc.yml", "stylelint.config.cjs", "stylelint.config.js", "stylelint.config.mjs"], [];
    "svelte" 0xd52c36 0xff6762 [], ["svelte"];
    "svg" 0xd47628 0xffa359 [], ["svg"];
    "svgo" 0x199f43 0x5ecc71 ["svgo.config.cjs", "svgo.config.js", "svgo.config.mjs", "svgo.config.ts"], [];
    "swift" 0xd47628 0xffa359 [], ["swift"];
    "table" 0x17a5af 0x64d1db [], ["csv", "ods", "tsv", "xls", "xlsx"];
    "tailwind" 0x1ca1c7 0x68cdf2 ["tailwind.config.cjs", "tailwind.config.js", "tailwind.config.mjs", "tailwind.config.ts"], [];
    "terraform" 0x693acf 0x9d6afb [".terraform.lock.hcl"], ["tf", "tfstate", "tfvars"];
    "text" 0x84848a 0xadadb1 [], ["cfg", "conf", "editorconfig", "env", "env.development", "env.local", "env.production", "ini", "log", "rst", "rtf", "txt"];
    "typescript" 0x1a85d4 0x69b1ff ["tsconfig.json"], ["cts", "mts", "ts"];
    "video" 0x84848a 0xadadb1 [], ["avi", "m4v", "mkv", "mov", "mp4", "ogv", "webm"];
    "vite" 0xa631be 0xd568ea ["vite.config.js", "vite.config.mjs", "vite.config.mts", "vite.config.ts"], [];
    "vscode" 0x1a85d4 0x69b1ff [], ["code-workspace"];
    "vue" 0x199f43 0x5ecc71 [], ["vue"];
    "wasm" 0x693acf 0x9d6afb [], ["wasm", "wast", "wat"];
    "webpack" 0x1a85d4 0x69b1ff ["webpack.config.babel.js", "webpack.config.cjs", "webpack.config.js", "webpack.config.mjs", "webpack.config.ts"], [];
    "yml" 0xd52c36 0xff6762 [], ["yaml", "yml"];
    "zig" 0xd47628 0xffa359 [], ["zig"];
    "zip" 0xd47628 0xffa359 [], ["7z", "bz2", "gz", "jar", "rar", "tar", "tgz", "war", "xz", "zip"];
};

fn kind_of(path: &str) -> &'static Kind {
    /// The names, and the endings.
    type Known = [HashMap<&'static str, &'static Kind>; 2];
    static KNOWN: LazyLock<Known> = LazyLock::new(|| {
        let by = |words: fn(&Kind) -> &'static [&'static str]| KINDS.iter().flat_map(|k| words(k).iter().map(move |word| (*word, k))).collect();
        [by(|k| k.names), by(|k| k.endings)]
    });
    let [names, endings] = &*KNOWN;
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_lowercase();
    // The longest ending that is known: `.env.local` is not a file of its own kind, `local`.
    let ending = || name.match_indices('.').find_map(|(dot, _)| endings.get(&name[dot + 1..]));
    names.get(name.as_str()).or_else(ending).copied().unwrap_or(&KINDS[0])
}

impl Kind {
    fn icon(&self, t: Tokens, size: f32) -> Vector {
        let ink = self.inks[usize::from(t.dark)];
        let ink = Color::from_rgb8((ink >> 16) as u8, (ink >> 8) as u8, ink as u8);
        if self.colored { icons::coloured(self.drawing, size, ink) } else { icons::mono(self.drawing, size, ink) }
    }
}

/// The icon of the file with this name or path.
pub fn file_icon(t: Tokens, path: &str, size: f32) -> Vector {
    kind_of(path).icon(t, size)
}

/// The icon of a language as a code block names it, when its files have one of their own
/// (`syntheticFileNameForLanguageId`, `hasSpecificPierreIconForFileName`).
pub fn language_icon(t: Tokens, language: &str, size: f32) -> Option<Vector> {
    kind_of_language(language).map(|kind| kind.icon(t, size))
}

fn kind_of_language(language: &str) -> Option<&'static Kind> {
    let language = language.to_lowercase();
    let ending = match language.as_str() {
        "bash" | "shell" | "shellscript" => "sh",
        "csharp" => "cs",
        "dockerfile" => return Some(kind_of("Dockerfile")),
        "javascript" => "js",
        "markdown" => "md",
        "plaintext" => "txt",
        "python" => "py",
        "ruby" => "rb",
        "rust" => "rs",
        "typescript" => "ts",
        "yaml" => "yml",
        other => other,
    };
    Some(kind_of(&format!("file.{ending}"))).filter(|kind| !std::ptr::eq(*kind, &KINDS[0]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_has_the_icon_of_its_kind() {
        let same = |a: &str, b: &str| std::ptr::eq(kind_of(a), kind_of(b));
        assert!(same("src/main.rs", "LIB.RS"));
        assert!(same("web\\App.tsx", "x.jsx") && !same("x.tsx", "x.ts"));
        assert!(same("package.json", "a/b/package.json") && !same("package.json", "other.json"), "by its whole name first");
        assert!(same(".env", "notes.txt") && same(".env.local", ".env"));
        assert!(same("post.mdx.tsx", "README.md"), "by the longest ending that is known");
        assert!(same("Makefile", "LICENSE") && std::ptr::eq(kind_of("Makefile"), &KINDS[0]), "the rest have a plain one");
        assert!(same("rs", "Makefile"), "an ending comes after a dot");
        assert!(same("Dockerfile", "docker-compose.yml") && !same("compose.yml", "ci.yml"));
    }

    #[test]
    fn a_language_has_the_icon_of_its_files() {
        for (language, file) in [("rust", "a.rs"), ("TypeScript", "a.ts"), ("shell", "a.sh"), ("zsh", "a.sh"), ("yaml", "a.yml"), ("dockerfile", "Dockerfile"), ("plaintext", "a.txt"), ("json", "a.json")] {
            assert!(kind_of_language(language).is_some_and(|kind| std::ptr::eq(kind, kind_of(file))), "{language}");
        }
        for plain in ["", "text", "toml", "csharp", "diff", "makefile"] {
            assert!(kind_of_language(plain).is_none(), "{plain} is written out");
        }
    }

    #[test]
    fn every_kind_is_told_from_the_others_and_drawn() {
        let mut seen = std::collections::HashSet::new();
        for kind in KINDS {
            for (list, words) in [kind.names, kind.endings].into_iter().enumerate() {
                for word in words {
                    assert!(seen.insert((list, *word)), "{word} is there twice");
                    assert_eq!(*word, word.to_lowercase());
                }
            }
            let doc = std::str::from_utf8(kind.drawing).unwrap();
            let tree = resvg::usvg::Tree::from_data(kind.drawing, &Default::default()).unwrap_or_else(|e| panic!("{doc}: {e}"));
            assert!(tree.root().has_children(), "{doc}");
            assert_eq!(kind.colored, doc.contains("=\"#"), "{doc}");
        }
    }
}
