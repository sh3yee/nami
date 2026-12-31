//! Host-provided images for the native Markdown surface.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use lume_markdown::{Block, Inline};
use lume_typeset::{ImageMetrics, ImageStatus};

/// Decoded, straight-alpha RGBA pixels in row-major order.
#[derive(Clone)]
pub struct MarkdownImage {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Arc<[u8]>,
    logical_size: (u32, u32),
}

impl MarkdownImage {
    /// Creates an image if the pixel buffer exactly matches the declared dimensions.
    pub fn from_rgba(width: u32, height: u32, rgba: impl Into<Arc<[u8]>>) -> Option<Self> {
        let rgba = rgba.into();
        let size = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        (width != 0 && height != 0 && rgba.len() == size).then_some(Self {
            width,
            height,
            rgba,
            logical_size: (width, height),
        })
    }

    /// Keeps the intrinsic logical size when the host stores a downsampled image.
    pub fn with_intrinsic_size(mut self, width: u32, height: u32) -> Self {
        self.logical_size = (width.max(1), height.max(1));
        self
    }
}

#[derive(Default)]
pub(crate) struct Images {
    entries: HashMap<PathBuf, MarkdownImage>,
    pub(crate) revision: u64,
}

impl Images {
    pub(crate) fn set(&mut self, key: &str, image: Option<MarkdownImage>) -> bool {
        if let Some(image) = image {
            self.entries.insert(PathBuf::from(key), image);
        } else if self.entries.remove(Path::new(key)).is_none() {
            return false;
        }
        self.revision = self.revision.wrapping_add(1);
        true
    }

    pub(crate) fn clear(&mut self) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        self.entries.clear();
        self.revision = self.revision.wrapping_add(1);
        true
    }

    pub(crate) fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(Path::new(key))
    }

    pub(crate) fn get(&self, path: &Path) -> Option<&MarkdownImage> {
        self.entries.get(path)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &MarkdownImage)> {
        self.entries
            .iter()
            .filter_map(|(k, v)| k.to_str().map(|s| (s, v)))
    }
}

impl ImageMetrics for Images {
    fn image_status(&self, path: &Path) -> Option<ImageStatus> {
        self.get(path).map(|img| ImageStatus::Ready {
            width: img.logical_size.0,
            height: img.logical_size.1,
            density: 1,
        })
    }
}

pub(crate) fn destinations(blocks: &[Block]) -> Vec<&str> {
    let mut seen = HashSet::new();
    let mut urls = Vec::new();
    fn add_inline<'a>(inline: &'a Inline, seen: &mut HashSet<&'a str>, out: &mut Vec<&'a str>) {
        for image in &inline.images {
            for url in std::iter::once(image.url.as_str()).chain(image.dark.as_deref()) {
                if seen.insert(url) {
                    out.push(url);
                }
            }
        }
    }
    fn visit<'a>(blocks: &'a [Block], seen: &mut HashSet<&'a str>, out: &mut Vec<&'a str>) {
        for block in blocks {
            match block {
                Block::Paragraph(inline) | Block::Heading(_, inline) => {
                    add_inline(inline, seen, out)
                }
                Block::Quote(_, children) | Block::Footnote(_, children) => {
                    visit(children, seen, out)
                }
                Block::Details {
                    summary, blocks, ..
                } => {
                    add_inline(summary, seen, out);
                    visit(blocks, seen, out);
                }
                Block::List(_, items) => {
                    for item in items {
                        visit(&item.blocks, seen, out);
                    }
                }
                Block::Table(_, rows, _) => {
                    for cell in rows.iter().flatten() {
                        add_inline(cell, seen, out);
                    }
                }
                Block::Code { .. } | Block::Math(..) | Block::Rule(_) => {}
            }
        }
    }
    visit(blocks, &mut seen, &mut urls);
    urls
}
