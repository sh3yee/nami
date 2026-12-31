//! Local image loading for the example host.

use std::fs::{self, File};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicU64, Ordering},
    mpsc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use image::{GenericImageView, ImageReader, Limits};
use lume_markdown_renderer::MarkdownImage;
use percent_encoding::percent_decode_str;
use resvg::{tiny_skia, usvg};
use winit::event_loop::EventLoopProxy;

use super::AppEvent;

const SOURCE_BYTES: u64 = 16 * 1024 * 1024;
const CACHE_BYTES: u64 = 32 * 1024 * 1024;
const PIXEL_LIMIT: u64 = 16_000_000;
const MAX_EDGE: u32 = 1536;

pub(crate) struct Loaded {
    pub revision: u64,
    pub images: Vec<(String, MarkdownImage)>,
}

struct Job {
    revision: u64,
    file: PathBuf,
    root: Option<String>,
    destinations: Vec<String>,
}

pub(crate) struct Loader {
    current: Arc<AtomicU64>,
    tx: Option<mpsc::Sender<Job>>,
    proxy: EventLoopProxy<AppEvent>,
}

impl Loader {
    pub fn new(proxy: EventLoopProxy<AppEvent>) -> Self {
        Self {
            current: Arc::new(AtomicU64::new(0)),
            tx: None,
            proxy,
        }
    }

    pub fn load(&mut self, file: &Path, root: Option<&str>, destinations: Vec<&str>) -> u64 {
        let revision = self.current.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        if destinations.is_empty() {
            return revision;
        }
        if self.tx.is_none() {
            let (tx, rx) = mpsc::channel::<Job>();
            let (current, proxy) = (Arc::clone(&self.current), self.proxy.clone());
            if std::thread::Builder::new()
                .name("markdown-images".into())
                .spawn(move || {
                    while let Ok(job) = rx.recv() {
                        if current.load(Ordering::Relaxed) == job.revision {
                            let loaded = load_images(job, &current);
                            if current.load(Ordering::Relaxed) == loaded.revision
                                && proxy.send_event(AppEvent::ImagesLoaded(loaded)).is_err()
                            {
                                break;
                            }
                        }
                    }
                })
                .is_ok()
            {
                self.tx = Some(tx);
            }
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(Job {
                revision,
                file: file.to_owned(),
                root: root.map(str::to_owned),
                destinations: destinations.into_iter().map(str::to_owned).collect(),
            });
        }
        revision
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.current.fetch_add(1, Ordering::Relaxed);
    }
}

fn load_images(job: Job, current: &AtomicU64) -> Loaded {
    let Job {
        revision,
        file,
        root,
        destinations,
    } = job;
    let parent = file.parent().unwrap_or_else(|| Path::new("."));
    let root = root.as_deref().and_then(|root| resolve_path(parent, root));
    let mut images = Vec::new();
    let mut bytes = 0;
    for url in destinations {
        if current.load(Ordering::Relaxed) != revision || bytes >= CACHE_BYTES {
            break;
        }
        let Some((data, svg)) = read_source(parent, root.as_deref(), &url) else {
            continue;
        };
        let Some((image, size)) = decode(&data, svg) else {
            continue;
        };
        if size <= CACHE_BYTES - bytes {
            images.push((url, image));
            bytes += size;
        }
    }
    Loaded { revision, images }
}

fn read_source(parent: &Path, root: Option<&Path>, url: &str) -> Option<(Vec<u8>, bool)> {
    if let Some(data) = url.strip_prefix("data:image/") {
        let (kind, payload) = data.split_once(',')?;
        if kind == "svg+xml" && payload.len() as u64 <= SOURCE_BYTES {
            return Some((percent_decode_str(payload).collect(), true));
        }
        let (kind, encoding) = kind.split_once(';')?;
        if encoding != "base64" || payload.len() as u64 > SOURCE_BYTES * 4 / 3 + 8 {
            return None;
        }
        let data = STANDARD.decode(payload).ok()?;
        return (data.len() as u64 <= SOURCE_BYTES).then_some((data, kind == "svg+xml"));
    }

    if url.starts_with("//") || url.starts_with(r"\\") {
        return None;
    }
    let path = if let Some(local) = url.strip_prefix("file:///") {
        // Photos supplies a file URI in the HTML clipboard fragment. Only accept
        // absolute local paths here, keeping link navigation and remote hosts separate.
        #[cfg(windows)]
        let absolute = resolve_path(Path::new(""), local)?;
        #[cfg(not(windows))]
        let absolute = resolve_path(Path::new(""), &format!("/{local}"))?;
        if !absolute.is_absolute() {
            return None;
        }
        absolute
    } else if let (Some(root), Some(url)) = (root, url.strip_prefix('/')) {
        resolve_path(root, url)?
    } else {
        resolve_path(parent, url)?
    };
    if !local_filesystem_path(&path)
        || !fs::metadata(&path)
            .ok()
            .is_some_and(|m| m.is_file() && m.len() <= SOURCE_BYTES)
    {
        return None;
    }
    let mut data = Vec::new();
    File::open(&path)
        .ok()?
        .take(SOURCE_BYTES + 1)
        .read_to_end(&mut data)
        .ok()?;
    let svg = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
    (data.len() as u64 <= SOURCE_BYTES).then_some((data, svg))
}

pub(super) fn resolve_path(parent: &Path, url: &str) -> Option<PathBuf> {
    let raw = url.split(['?', '#']).next()?;
    let decoded = percent_decode_str(raw).decode_utf8().ok()?;
    if decoded.is_empty() || decoded.contains('\0') {
        return None;
    }
    let path = Path::new(decoded.as_ref());
    if !local_filesystem_path(path) {
        return None;
    }
    Some(parent.join(path))
}

fn local_filesystem_path(path: &Path) -> bool {
    let text = path.to_string_lossy();
    #[cfg(windows)]
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    if text.starts_with("//") || text.starts_with(r"\\") || text.starts_with(r"UNC\") {
        return false;
    }
    #[cfg(windows)]
    if let Some((drive, tail)) = text.split_once(':') {
        return drive.len() == 1
            && drive.as_bytes()[0].is_ascii_alphabetic()
            && tail.starts_with(['/', '\\'])
            && !tail.contains(':');
    }
    !text.contains(':')
}

fn decode(bytes: &[u8], svg: bool) -> Option<(MarkdownImage, u64)> {
    if svg {
        let (w, h, width, height, rgba) = decode_svg(bytes)?;
        return Some((
            MarkdownImage::from_rgba(w, h, rgba)?.with_intrinsic_size(width, height),
            u64::from(w) * u64::from(h) * 4,
        ));
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder().ok()?;
    let (width, height) = image::ImageDecoder::dimensions(&decoder);
    if u64::from(width) * u64::from(height) > PIXEL_LIMIT {
        return None;
    }
    let full = image::DynamicImage::from_decoder(decoder).ok()?;
    let fitted = if width.max(height) > MAX_EDGE {
        full.thumbnail(MAX_EDGE, MAX_EDGE)
    } else {
        full
    };
    let (w, h) = fitted.dimensions();
    let rgba = fitted.into_rgba8().into_raw();
    Some((
        MarkdownImage::from_rgba(w, h, rgba)?.with_intrinsic_size(width, height),
        u64::from(w) * u64::from(h) * 4,
    ))
}

fn decode_svg(bytes: &[u8]) -> Option<(u32, u32, u32, u32, Vec<u8>)> {
    static FONT_DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    if bytes.len() > 2 * 1024 * 1024 {
        return None;
    }
    let svg = std::str::from_utf8(bytes).ok()?;
    let options = usvg::Options {
        fontdb: Arc::clone(FONT_DB.get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            #[cfg(windows)]
            if let Some(root) = std::env::var_os("WINDIR") {
                let fonts = Path::new(&root).join("Fonts");
                for name in [
                    "segoeui.ttf",
                    "times.ttf",
                    "consola.ttf",
                    "msyh.ttc",
                    "simsun.ttc",
                ] {
                    if let Ok(data) = fs::read(fonts.join(name)) {
                        db.load_font_data(data);
                    }
                }
                db.set_sans_serif_family("Segoe UI");
                db.set_serif_family("Times New Roman");
                db.set_monospace_family("Consolas");
            }
            Arc::new(db)
        })),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _| None),
            resolve_data: Box::new(|_, _, _| None),
        },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(svg, &options).ok()?;
    let size = tree.size();
    let scale = (MAX_EDGE as f32 / size.width().max(size.height())).min(1.0);
    let w = (size.width() * scale).round().max(1.0) as u32;
    let h = (size.height() * scale).round().max(1.0) as u32;
    let mut map = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut map.as_mut(),
    );
    let mut rgba = map.take();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha > 0 && alpha < 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    Some((
        w,
        h,
        size.width().round() as u32,
        size.height().round() as u32,
        rgba,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uri_images_resolve_utf8_and_reject_network_paths() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("中文 sample.png");
        std::fs::write(&path, b"pixels").unwrap();
        let file = path
            .to_string_lossy()
            .replace('\\', "/")
            .replace(' ', "%20");
        let url = format!("file:///{}", file.trim_start_matches('/'));
        let (contents, _) = read_source(temp.path(), None, &url).unwrap();
        assert_eq!(contents, b"pixels");
        assert!(read_source(temp.path(), None, "file://server/share/a.png").is_none());
        assert!(read_source(temp.path(), None, "file://///server/share/a.png").is_none());
    }
}
