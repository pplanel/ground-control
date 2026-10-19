//! What a project says it is: the first paragraph of its README, for its
//! overview.
//!
//! The excerpt is plain markdown, read by a plain function, so it is
//! tested without a file: the title and other headings, badges, images,
//! HTML and code are left out, and what is left of the first paragraph
//! after them is the project's description.
//!
//! ```
//! use gc_backend::readme::excerpt;
//!
//! let readme = "# Ground Control\n\n[![CI](https://x/badge.svg)](https://x)\n\nA terminal **command center**\nshaped like a chat lobby.\n\nMore later.\n";
//! assert_eq!(
//!     excerpt(readme).as_deref(),
//!     Some("A terminal **command center**\nshaped like a chat lobby.")
//! );
//! ```

use std::path::Path;

/// The names a README goes by, in the order they are looked for.
const NAMES: &[&str] = &["README.md", "readme.md", "Readme.md", "README"];

/// The first paragraph of the README in the directory `dir`, if it has
/// one that says something.
pub async fn read(dir: &Path) -> Option<String> {
    excerpt(&text(dir).await?)
}

/// The whole README in the directory `dir`, if it has one.
pub(crate) async fn text(dir: &Path) -> Option<String> {
    for name in NAMES {
        if let Ok(text) = tokio::fs::read_to_string(dir.join(name)).await {
            return Some(text);
        }
    }
    None
}

/// The first paragraph of the markdown `text` that is prose: headings
/// (the title among them), badges, images, HTML, code blocks, tables and
/// rules are left out, and so are images inside the paragraph. `None`
/// when no such paragraph is left.
pub fn excerpt(text: &str) -> Option<String> {
    let mut paragraph: Vec<String> = Vec::new();
    let mut fenced = false;
    let lines: Vec<&str> = text.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            if !paragraph.is_empty() {
                break;
            }
            continue;
        }
        let underlined = lines.get(i + 1).is_some_and(|next| is_underline(next));
        let skipped = fenced || trimmed.is_empty() || is_furniture(trimmed) || underlined;
        if skipped {
            if !paragraph.is_empty() {
                break;
            }
            continue;
        }
        let prose = without_images(trimmed);
        let words: Vec<&str> = prose.split_whitespace().collect();
        if !words.is_empty() {
            paragraph.push(words.join(" "));
        }
    }
    (!paragraph.is_empty()).then(|| paragraph.join("\n"))
}

/// Whether `line` is no prose: a heading, a setext underline or a rule,
/// HTML, a table row, or nothing but images and links to them (badges).
fn is_furniture(line: &str) -> bool {
    line.starts_with('#')
        || is_underline(line)
        || line.starts_with('<')
        || line.starts_with('|')
        || without_images(line).trim().is_empty()
}

/// Whether `line` underlines the line above as a heading (`===`, `---`)
/// or is a rule (`***`).
fn is_underline(line: &str) -> bool {
    let line = line.trim();
    line.len() >= 3
        && ['=', '-', '*', '_']
            .iter()
            .any(|&c| line.chars().all(|l| l == c || l == ' '))
}

/// `line` without its images, `![alt](src)`, nor links around them
/// (`[![alt](src)](href)`, as badges are written).
fn without_images(line: &str) -> String {
    let mut out = line.to_string();
    // Badges first: a link whose text is an image.
    while let Some(start) = out.find("[![") {
        let Some(end) = closing(&out[start..], "](", 2).map(|e| e + start) else {
            break;
        };
        out.replace_range(start..end, "");
    }
    while let Some(start) = out.find("![") {
        let Some(end) = closing(&out[start..], "](", 1).map(|e| e + start) else {
            break;
        };
        out.replace_range(start..end, "");
    }
    out
}

/// Where the `nth` link target in `text` ends (just after its `)`), the
/// targets found by `opener`; `None` when one isn't closed.
fn closing(text: &str, opener: &str, nth: usize) -> Option<usize> {
    let mut at = 0;
    for _ in 0..nth {
        let open = text[at..].find(opener)? + at + opener.len();
        let close = text[open..].find(')')? + open;
        at = close + 1;
    }
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_and_badges_are_left_out() {
        let readme = "\
# claude-mesh

[![CI](https://github.com/x/y/actions/workflows/ci.yml/badge.svg)](https://github.com/x/y) [![license](https://img.shields.io/x)](LICENSE)

Keeps Claude Code's sessions the same on every Mac.

## Install
";
        assert_eq!(
            excerpt(readme).as_deref(),
            Some("Keeps Claude Code's sessions the same on every Mac.")
        );
    }

    #[test]
    fn images_html_and_code_are_left_out() {
        let readme = "\
<p align=\"center\"><img src=\"logo.png\"></p>

![screenshot](docs/shot.png)

```sh
cargo run
```

Ground Control ![icon](i.png) in one line.
";
        assert_eq!(
            excerpt(readme).as_deref(),
            Some("Ground Control in one line.")
        );
    }

    #[test]
    fn a_setext_title_is_a_heading_too() {
        let readme = "Airshell\n========\n\nSSH between nearby Macs.\nOver AWDL.\n\nNext.\n";
        assert_eq!(
            excerpt(readme).as_deref(),
            Some("SSH between nearby Macs.\nOver AWDL.")
        );
    }

    #[test]
    fn a_readme_of_headings_and_badges_says_nothing() {
        assert_eq!(excerpt("# Title\n\n[![a](b)](c)\n\n## More\n---\n"), None);
        assert_eq!(excerpt(""), None);
    }

    #[test]
    fn this_projects_readme_reads() {
        let readme = include_str!("../../../README.md");
        let text = excerpt(readme).expect("an excerpt");
        assert!(text.starts_with("A terminal command center"), "{text}");
    }
}
