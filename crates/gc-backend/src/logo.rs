//! A project's logo: found in its working copy, decoded, and shrunk to
//! what a terminal shows of it.
//!
//! The file chosen for the project wins; otherwise the first of these
//! that exists in its working copy: `logo.svg`, `logo.png`, `logo.jpg`,
//! `logo.jpeg`, then the same names under `assets/`, then under
//! `.github/`, and last the first image its README shows from the
//! repository (a relative path; badges and other links elsewhere are
//! passed over). SVG is rasterized; PNG and JPEG are decoded.
//!
//! Where to look is said by plain functions, tested without files:
//!
//! ```
//! use std::path::PathBuf;
//! use gc_backend::logo::{candidates, readme_image};
//!
//! let readme = "[![CI](https://x/badge.svg)](https://x)\n\n<img src=\"./docs/mark.png\" width=80>\n";
//! assert_eq!(readme_image(readme), Some(PathBuf::from("docs/mark.png")));
//!
//! let order = candidates(Some(readme));
//! assert_eq!(order.first(), Some(&PathBuf::from("logo.svg")));
//! assert_eq!(order.last(), Some(&PathBuf::from("docs/mark.png")));
//! ```

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use gc_domain::project::Logo;
use image::imageops::FilterType;
use resvg::{tiny_skia, usvg};

/// The longest side a logo keeps, in pixels: enough for eight rows of
/// a terminal with large cells, and small enough to keep in memory and
/// send to the terminal quickly.
pub const MAX_SIDE: u32 = 384;

/// The directories looked in, in order, the working copy first.
const DIRS: &[&str] = &["", "assets", ".github"];

/// The extensions read, in the order they are looked for.
const EXTENSIONS: &[&str] = &["svg", "png", "jpg", "jpeg"];

/// Where a logo may be in a working copy, relative to it, in the order
/// they are looked for: `logo.*` in the working copy, `assets/` and
/// `.github/`, then the first image of its README, `readme`, if it shows
/// one from the repository.
pub fn candidates(readme: Option<&str>) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = DIRS
        .iter()
        .flat_map(|dir| {
            EXTENSIONS
                .iter()
                .map(move |ext| Path::new(dir).join(format!("logo.{ext}")))
        })
        .collect();
    paths.extend(readme.and_then(readme_image));
    paths
}

/// The first image the markdown `readme` shows from its repository, as
/// a path relative to it: written `![alt](path)` or `<img src="path">`,
/// in a format read here. Images elsewhere (a URL, an absolute path, a
/// path out of the repository) are passed over, such as badges.
pub fn readme_image(readme: &str) -> Option<PathBuf> {
    let mut rest = readme;
    let mut found = Vec::new();
    // Every image source, in the order they appear.
    loop {
        let markdown = rest.find("![");
        let html = rest.find("<img");
        let (at, source) = match (markdown, html) {
            (Some(m), Some(h)) if h < m => (h, html_source(&rest[h..])),
            (Some(m), _) => (m, markdown_source(&rest[m..])),
            (None, Some(h)) => (h, html_source(&rest[h..])),
            (None, None) => break,
        };
        found.extend(source);
        rest = &rest[at + 2..];
    }
    found.into_iter().find_map(|source| relative(&source))
}

/// The target of the markdown image that `text` starts with.
fn markdown_source(text: &str) -> Option<String> {
    let open = text.find("](")? + 2;
    let close = text[open..].find(')')? + open;
    let target = text[open..close].trim();
    // `![alt](path "title")`
    let path = target.split_whitespace().next()?;
    Some(path.trim_matches(['<', '>']).to_string())
}

/// The `src` of the HTML `<img>` tag that `text` starts with.
fn html_source(text: &str) -> Option<String> {
    let tag = &text[..text.find('>').unwrap_or(text.len())];
    let at = tag.find("src=")? + 4;
    let value = &tag[at..];
    let quote = value.chars().next()?;
    let source = if quote == '"' || quote == '\'' {
        let value = &value[1..];
        &value[..value.find(quote)?]
    } else {
        value.split_whitespace().next()?
    };
    Some(source.to_string())
}

/// `source` as a path in the repository, if it is one and in a format
/// read here: no URL, not absolute, not out of it.
fn relative(source: &str) -> Option<PathBuf> {
    let source = source.split(['?', '#']).next()?;
    if source.contains("://") || source.starts_with("data:") || source.starts_with('/') {
        return None;
    }
    let path: PathBuf = Path::new(source)
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    let inside = path.components().all(|c| matches!(c, Component::Normal(_)));
    (inside && readable(&path)).then_some(path)
}

/// Whether `path` is in a format read here, by its extension.
fn readable(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The logo file for the working copy `dir`: `chosen` if given and there
/// (relative to `dir` unless absolute), else the first of
/// [`candidates`] that is a file.
pub async fn find(dir: &Path, chosen: Option<&Path>) -> Option<PathBuf> {
    if let Some(chosen) = chosen {
        let path = dir.join(chosen);
        if is_file(&path).await {
            return Some(path);
        }
    }
    let readme = crate::readme::text(dir).await;
    for candidate in candidates(readme.as_deref()) {
        let path = dir.join(candidate);
        if is_file(&path).await {
            return Some(path);
        }
    }
    None
}

async fn is_file(path: &Path) -> bool {
    tokio::fs::metadata(path).await.is_ok_and(|m| m.is_file())
}

/// The picture in `bytes`, from a file named `path` (whose extension
/// says SVG or not), no more than [`MAX_SIDE`] pixels on its longest
/// side; `None` when it can't be read.
///
/// ```
/// use std::path::Path;
/// use gc_backend::logo::decode;
///
/// let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="#f0f"/></svg>"##;
/// let logo = decode(Path::new("logo.svg"), svg).expect("a picture");
/// assert_eq!((logo.width(), logo.height()), (384, 192), "drawn as large as it is kept");
/// assert_eq!(&logo.rgba()[..4], &[0xff, 0x00, 0xff, 0xff]);
/// assert!(decode(Path::new("logo.png"), b"not a png").is_none());
/// ```
pub fn decode(path: &Path, bytes: &[u8]) -> Option<Logo> {
    let svg = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    if svg {
        rasterize(bytes)
    } else {
        let image = image::load_from_memory(bytes).ok()?;
        let image = if image.width().max(image.height()) > MAX_SIDE {
            image.resize(MAX_SIDE, MAX_SIDE, FilterType::Triangle)
        } else {
            image
        };
        let rgba = image.to_rgba8();
        Logo::new(rgba.width(), rgba.height(), rgba.into_raw())
    }
}

/// The SVG in `bytes`, drawn with its longest side [`MAX_SIDE`] pixels.
fn rasterize(bytes: &[u8]) -> Option<Logo> {
    let mut options = usvg::Options::default();
    // Text needs fonts, and finding the system's takes a while: only
    // for the logos that have some, and once.
    if bytes.windows(5).any(|w| w == b"<text") {
        options.fontdb = system_fonts();
    }
    let tree = usvg::Tree::from_data(bytes, &options).ok()?;
    let size = tree.size();
    let scale = MAX_SIDE as f32 / size.width().max(size.height());
    let width = (size.width() * scale).round().max(1.0) as u32;
    let height = (size.height() * scale).round().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    // tiny-skia keeps premultiplied alpha; pictures are straight.
    let rgba = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    Logo::new(width, height, rgba)
}

/// The fonts installed on this machine, found once.
fn system_fonts() -> Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut fonts = usvg::fontdb::Database::new();
            fonts.load_system_fonts();
            Arc::new(fonts)
        })
        .clone()
}

/// The logos read so far, by file, so one is decoded again only when
/// its file changes.
#[derive(Debug, Default)]
pub struct Logos {
    read: HashMap<PathBuf, (Option<SystemTime>, u64, Option<Logo>)>,
}

impl Logos {
    /// The logo of the working copy `dir`, `chosen` winning as in
    /// [`find`]; decoded off the async threads, and only when its file is
    /// new or changed since last read.
    pub async fn read(&mut self, dir: &Path, chosen: Option<&Path>) -> Option<Logo> {
        let path = find(dir, chosen).await?;
        let meta = tokio::fs::metadata(&path).await.ok()?;
        let stamp = (meta.modified().ok(), meta.len());
        if let Some((modified, len, logo)) = self.read.get(&path)
            && (*modified, *len) == stamp
        {
            return logo.clone();
        }
        let bytes = tokio::fs::read(&path).await.ok()?;
        let file = path.clone();
        let logo = tokio::task::spawn_blocking(move || decode(&file, &bytes))
            .await
            .ok()
            .flatten();
        if logo.is_none() {
            tracing::debug!(path = %path.display(), "logo: can't be read");
        }
        self.read.insert(path, (stamp.0, stamp.1, logo.clone()));
        logo
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_working_copy_then_assets_then_github_then_the_readme() {
        let order: Vec<String> = candidates(Some("![logo](img/mark.svg)"))
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        assert_eq!(
            order,
            [
                "logo.svg",
                "logo.png",
                "logo.jpg",
                "logo.jpeg",
                "assets/logo.svg",
                "assets/logo.png",
                "assets/logo.jpg",
                "assets/logo.jpeg",
                ".github/logo.svg",
                ".github/logo.png",
                ".github/logo.jpg",
                ".github/logo.jpeg",
                "img/mark.svg",
            ]
        );
    }

    #[test]
    fn the_readmes_first_image_from_the_repository() {
        let readme = "\
# airshell

[![CI](https://github.com/x/y/badge.svg)](https://github.com/x/y)
![shot](/abs/shot.png) ![up](../outside.png) ![anim](demo.gif)

![mark](docs/mark.png \"the mark\") ![later](later.png)
";
        assert_eq!(readme_image(readme), Some(PathBuf::from("docs/mark.png")));
        assert_eq!(
            readme_image("<p><img width=60 src='art/logo.PNG?raw=true'></p>"),
            Some(PathBuf::from("art/logo.PNG"))
        );
        assert_eq!(readme_image("# Nothing\n\nNo pictures."), None);
    }

    /// A scratch working copy, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "gc-logo-{name}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("a scratch dir");
            Self(dir)
        }

        fn put(&self, path: &str, bytes: &[u8]) {
            let path = self.0.join(path);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("dirs");
            std::fs::write(path, bytes).expect("written");
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const SQUARE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="#0f0"/></svg>"##;

    #[tokio::test]
    async fn lookup_takes_the_first_there_and_the_chosen_file_wins() {
        let copy = Scratch::new("lookup");
        let dir = copy.0.as_path();
        assert_eq!(find(dir, None).await, None, "nothing yet");
        copy.put("README.md", b"# x\n\n![mark](docs/mark.svg)\n");
        copy.put("docs/mark.svg", SQUARE);
        assert_eq!(find(dir, None).await, Some(dir.join("docs/mark.svg")));
        copy.put(".github/logo.png", b"png");
        assert_eq!(find(dir, None).await, Some(dir.join(".github/logo.png")));
        copy.put("assets/logo.svg", SQUARE);
        assert_eq!(find(dir, None).await, Some(dir.join("assets/logo.svg")));
        copy.put("logo.png", b"png");
        assert_eq!(find(dir, None).await, Some(dir.join("logo.png")));
        let chosen = Path::new("docs/mark.svg");
        assert_eq!(
            find(dir, Some(chosen)).await,
            Some(dir.join("docs/mark.svg")),
            "the chosen file wins"
        );
        let missing = Path::new("gone.svg");
        assert_eq!(
            find(dir, Some(missing)).await,
            Some(dir.join("logo.png")),
            "unless it isn't there"
        );
    }

    #[tokio::test]
    async fn a_logo_is_read_and_kept_until_its_file_changes() {
        let copy = Scratch::new("read");
        copy.put("logo.svg", SQUARE);
        let mut logos = Logos::default();
        let logo = logos.read(&copy.0, None).await.expect("a logo");
        assert_eq!((logo.width(), logo.height()), (MAX_SIDE, MAX_SIDE));
        assert_eq!(&logo.rgba()[..4], &[0, 0xff, 0, 0xff]);
        let again = logos.read(&copy.0, None).await.expect("still");
        assert!(std::ptr::eq(logo.rgba(), again.rgba()), "not decoded again");
    }

    #[test]
    fn large_pictures_are_shrunk_and_keep_their_shape() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(800, 400, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("encoded");
        let logo = decode(Path::new("logo.png"), &png).expect("decoded");
        assert_eq!((logo.width(), logo.height()), (MAX_SIDE, MAX_SIDE / 2));
    }
}
