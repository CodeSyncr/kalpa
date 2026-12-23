//! xar archives: the container of flat installer packages (`.pkg`) and of
//! Xcode's `.xip`. A header, a zlib-compressed XML table of contents, then
//! the files' data (the heap).

use crate::dev::{bad, be16, be64};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    Symlink,
    Other,
}

#[derive(Clone, Debug)]
pub struct Item {
    /// Path inside the archive, "/"-separated.
    pub path: String,
    pub kind: Kind,
    /// The stored data: where in the heap, how long, how it's encoded.
    pub offset: u64,
    pub length: u64,
    /// Its size once decoded.
    pub size: u64,
    pub encoding: String,
    pub link: Option<String>,
    pub mode: u32,
}

pub struct Xar {
    path: std::path::PathBuf,
    heap: u64,
    pub items: Vec<Item>,
}

impl Xar {
    pub fn open(path: &Path) -> io::Result<Xar> {
        let mut f = File::open(path)?;
        let mut h = [0u8; 28];
        f.read_exact(&mut h)?;
        if &h[0..4] != b"xar!" {
            return Err(bad("not a xar archive"));
        }
        let header = be16(&h, 4) as u64;
        let toc_len = be64(&h, 8);
        let toc_raw = be64(&h, 16);
        if toc_len > 256 << 20 || toc_raw > 1 << 30 {
            return Err(bad("xar: table of contents too large"));
        }
        f.seek(SeekFrom::Start(header))?;
        let mut z = vec![0u8; toc_len as usize];
        f.read_exact(&mut z)?;
        let toc = crate::compress::zlib(&z, toc_raw as usize)?;
        let text = String::from_utf8_lossy(&toc);
        let doc = roxmltree::Document::parse(&text).map_err(|e| bad(format!("xar: table of contents: {e}")))?;
        let mut items = Vec::new();
        let toc_node = doc.root_element().children().find(|n| n.has_tag_name("toc")).ok_or_else(|| bad("xar: no toc"))?;
        for f in toc_node.children().filter(|n| n.has_tag_name("file")) {
            walk(f, "", &mut items);
        }
        Ok(Xar { path: path.to_path_buf(), heap: header + toc_len, items })
    }

    pub fn find(&self, path: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.path == path)
    }

    /// The decoded data of an item, as a stream.
    pub fn reader(&self, item: &Item) -> io::Result<Box<dyn Read + Send>> {
        let mut f = File::open(&self.path)?;
        f.seek(SeekFrom::Start(self.heap + item.offset))?;
        let raw = io::BufReader::with_capacity(1 << 20, f.take(item.length));
        Ok(match item.encoding.as_str() {
            "application/x-gzip" => Box::new(flate2::read::ZlibDecoder::new(raw)),
            "application/x-bzip2" => Box::new(bzip2::read::MultiBzDecoder::new(raw)),
            "" | "application/octet-stream" => Box::new(raw),
            e => return Err(bad(format!("xar: unsupported encoding {e}"))),
        })
    }

    pub fn read_all(&self, item: &Item) -> io::Result<Vec<u8>> {
        let mut v = Vec::with_capacity(item.size.min(1 << 30) as usize);
        self.reader(item)?.read_to_end(&mut v)?;
        Ok(v)
    }
}

fn text<'a>(n: roxmltree::Node<'a, 'a>, tag: &str) -> Option<&'a str> {
    n.children().find(|c| c.has_tag_name(tag)).and_then(|c| c.text())
}

fn walk(n: roxmltree::Node, parent: &str, out: &mut Vec<Item>) {
    let name = text(n, "name").unwrap_or("");
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return;
    }
    let path = if parent.is_empty() { name.to_string() } else { format!("{parent}/{name}") };
    let kind = match text(n, "type").unwrap_or("file") {
        "file" => Kind::File,
        "directory" => Kind::Dir,
        "symlink" => Kind::Symlink,
        _ => Kind::Other,
    };
    let data = n.children().find(|c| c.has_tag_name("data"));
    let num = |tag: &str| data.and_then(|d| text(d, tag)).and_then(|t| t.trim().parse::<u64>().ok()).unwrap_or(0);
    let encoding = data
        .and_then(|d| d.children().find(|c| c.has_tag_name("encoding")))
        .and_then(|e| e.attribute("style"))
        .unwrap_or("")
        .to_string();
    let link = n.children().find(|c| c.has_tag_name("link")).and_then(|l| l.text()).map(|s| s.to_string());
    let mode = text(n, "mode").and_then(|m| u32::from_str_radix(m.trim(), 8).ok()).unwrap_or(if kind == Kind::Dir { 0o755 } else { 0o644 });
    out.push(Item { path: path.clone(), kind, offset: num("offset"), length: num("length"), size: num("size"), encoding, link, mode });
    for c in n.children().filter(|c| c.has_tag_name("file")) {
        walk(c, &path, out);
    }
}
