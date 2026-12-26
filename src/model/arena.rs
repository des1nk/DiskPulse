use std::collections::HashSet;
use std::hash::{Hash, Hasher};

use rustc_hash::{FxHashMap, FxHasher};

use super::format::today_epoch_days;

/// Sentinel value representing no node index in compact `u32` handles.
pub const NONE: u32 = u32::MAX;

/// Synthetic virtual tile ID for free disk space (only used in layout visualization, never stored in `nodes`).
pub const VIRTUAL_FREE: u32 = u32::MAX - 1;

/// Synthetic virtual tile ID for unaccounted/inaccessible volume space (VSS, protected folders, NTFS overhead).
pub const VIRTUAL_UNACCOUNTED: u32 = u32::MAX - 2;

/// Synthetic tile ID representing a collapsed group of tiny low-area sibling items on the Treemap.
pub const VIRTUAL_COLLAPSED: u32 = u32::MAX - 3;

#[inline]
pub fn is_virtual_node(id: u32) -> bool {
    id == VIRTUAL_FREE || id == VIRTUAL_UNACCOUNTED
}

#[inline]
pub fn is_collapsed_node(id: u32) -> bool {
    id == VIRTUAL_COLLAPSED
}

#[inline]
pub fn is_synthetic_node(id: u32) -> bool {
    id == VIRTUAL_FREE || id == VIRTUAL_UNACCOUNTED || id == VIRTUAL_COLLAPSED
}

/// Which size metric to visualize and sort by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeMetric {
    /// Logical file size (`file_size`).
    Logical,
    /// Physical space allocated on disk (`allocated_size`, accounts for clusters, sparse & compressed files).
    Allocated,
}

impl SizeMetric {
    pub fn label(self) -> &'static str {
        match self {
            SizeMetric::Logical => "Размер",
            SizeMetric::Allocated => "На диске",
        }
    }
}

/// High-level semantic file category used for visual encoding and breakdown analytics.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileCategory {
    Folder = 0,
    Video = 1,
    Image = 2,
    Audio = 3,
    Archive = 4,
    Code = 5,
    Document = 6,
    Executable = 7,
    DiskImage = 8,
    Database = 9,
    GameAsset = 10,
    System = 11,
    Other = 12,
}

impl FileCategory {
    pub const COUNT: usize = 13;

    pub const ALL: [FileCategory; Self::COUNT] = [
        FileCategory::Folder,
        FileCategory::Video,
        FileCategory::Image,
        FileCategory::Audio,
        FileCategory::Archive,
        FileCategory::Code,
        FileCategory::Document,
        FileCategory::Executable,
        FileCategory::DiskImage,
        FileCategory::Database,
        FileCategory::GameAsset,
        FileCategory::System,
        FileCategory::Other,
    ];

    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Folder,
            1 => Self::Video,
            2 => Self::Image,
            3 => Self::Audio,
            4 => Self::Archive,
            5 => Self::Code,
            6 => Self::Document,
            7 => Self::Executable,
            8 => Self::DiskImage,
            9 => Self::Database,
            10 => Self::GameAsset,
            11 => Self::System,
            _ => Self::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Folder => "Папки",
            Self::Video => "Видео",
            Self::Image => "Изображения",
            Self::Audio => "Аудио",
            Self::Archive => "Архивы",
            Self::Code => "Код",
            Self::Document => "Документы",
            Self::Executable => "Программы",
            Self::DiskImage => "Образы дисков",
            Self::Database => "Базы данных",
            Self::GameAsset => "Игровые архивы",
            Self::System => "Системные",
            Self::Other => "Прочее",
        }
    }

    /// Classify a lowercase file extension (without leading dot) into a semantic category.
    pub fn from_extension(ext: &str) -> Self {
        match ext {
            // Video
            "mp4" | "mkv" | "avi" | "mov" | "wmv" | "flv" | "webm" | "m4v" | "mpg" | "mpeg"
            | "mts" | "m2ts" | "vob" | "3gp" | "ogv" | "braw" | "r3d" => Self::Video,

            // Images & design
            "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "svg" | "ico" | "tif" | "tiff"
            | "psd" | "psb" | "ai" | "eps" | "heic" | "heif" | "avif" | "raw" | "cr2" | "cr3"
            | "nef" | "arw" | "dng" | "dds" | "tga" | "exr" | "hdr" | "xcf" | "fig" => Self::Image,

            // Audio
            "mp3" | "wav" | "flac" | "ogg" | "aac" | "m4a" | "wma" | "opus" | "aiff" | "alac"
            | "mid" | "midi" | "ape" | "dsf" => Self::Audio,

            // Archives & packages
            "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "lz4" | "cab"
            | "nupkg" | "whl" | "jar" | "war" | "apk" | "ipa" | "deb" | "rpm" | "crx" | "asar" => {
                Self::Archive
            }

            // Code & config
            "rs" | "c" | "cc" | "cpp" | "cxx" | "h" | "hpp" | "cs" | "java" | "kt" | "kts"
            | "py" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "go" | "rb" | "php" | "swift"
            | "dart" | "lua" | "zig" | "nim" | "scala" | "r" | "sh" | "ps1" | "psm1" | "bat"
            | "cmd" | "html" | "htm" | "css" | "scss" | "less" | "json" | "jsonc" | "yaml"
            | "yml" | "toml" | "xml" | "ini" | "cfg" | "conf" | "sql" | "graphql" | "proto"
            | "vue" | "svelte" | "wasm" | "rlib" | "rmeta" | "pdb" | "obj" | "o" | "a" | "lib" => {
                Self::Code
            }

            // Documents & books
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "xlsm" | "ppt" | "pptx" | "odt" | "ods"
            | "odp" | "rtf" | "txt" | "md" | "markdown" | "epub" | "fb2" | "djvu" | "mobi"
            | "chm" | "one" | "onenote" | "pst" | "ost" | "eml" | "msg" => Self::Document,

            // Executables & libraries
            "exe" | "dll" | "msi" | "msix" | "appx" | "msu" | "so" | "dylib" | "ocx" | "cpl"
            | "scr" | "com" | "node" | "pyd" => Self::Executable,

            // Disk & VM images / container layers
            "iso" | "img" | "vhd" | "vhdx" | "vmdk" | "vdi" | "qcow2" | "wim" | "esd" | "swm"
            | "dmg" | "ova" | "ovf" | "bin" | "cue" | "mdf" | "mds" | "nrg" | "ffu" => {
                Self::DiskImage
            }

            // Databases & datasets & logs
            "db" | "db3" | "sqlite" | "sqlite3" | "ldb" | "ndf" | "ldf" | "bak" | "mdb" | "accdb"
            | "parquet" | "arrow" | "feather" | "h5" | "hdf5" | "npy" | "npz" | "pt" | "pth"
            | "ckpt" | "safetensors" | "gguf" | "onnx" | "csv" | "tsv" | "ndjson" | "jsonl" => {
                Self::Database
            }

            // Game archives & 3D assets
            "pak" | "ucas" | "utoc" | "uasset" | "uexp" | "vpk" | "wad" | "bsa" | "ba2" | "rpf"
            | "pck" | "bundle" | "assets" | "ress" | "resource" | "forge" | "mpq" | "casc"
            | "bik" | "bk2" | "bnk" | "wem" | "fbx" | "blend" | "glb" | "gltf" | "stl" => {
                Self::GameAsset
            }

            // Windows system / diagnostics / swap
            "sys" | "dmp" | "mdmp" | "etl" | "evtx" | "evt" | "pf" | "cat" | "inf" | "drv"
            | "mui" | "mum" | "manifest" | "log" | "tmp" | "temp" | "dat" | "regtrans-ms"
            | "blf" => Self::System,

            _ => Self::Other,
        }
    }
}

pub const FLAG_IS_DIR: u8 = 1 << 0;
pub const FLAG_SYSTEM_META: u8 = 1 << 1;
pub const FLAG_ACCESS_DENIED: u8 = 1 << 2;
pub const FLAG_SKIPPED_FAST: u8 = 1 << 3;
pub const FLAG_DELETED: u8 = 1 << 4;

/// Ultra-compact 48-byte flat-arena node.
/// 1,000,000 files occupy only ~48 MB of node storage plus ~18-24 MB of contiguous filename bytes!
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Node {
    pub size: u64,
    pub allocated: u64,
    pub parent: u32,
    pub first_child: u32,
    pub next_sibling: u32,
    pub name_offset: u32,
    pub file_count: u32,
    pub dir_count: u32,
    pub name_len: u16,
    pub ext_id: u16,
    pub flags: u8,
    pub category: u8,
    /// Last modification date in days since 1970-01-01 (`0` = unknown). Occupies the existing
    /// 2-byte alignment slot so `size_of::<Node>()` stays EXACTLY 48 bytes (zero extra RAM!).
    pub modified_days: u16,
}

const _: () = assert!(std::mem::size_of::<Node>() == 48);

impl Node {
    #[inline]
    pub fn is_dir(&self) -> bool {
        (self.flags & FLAG_IS_DIR) != 0
    }

    #[inline]
    pub fn is_system_meta(&self) -> bool {
        (self.flags & FLAG_SYSTEM_META) != 0
    }

    #[inline]
    pub fn is_access_denied(&self) -> bool {
        (self.flags & FLAG_ACCESS_DENIED) != 0
    }

    #[inline]
    pub fn is_skipped_fast(&self) -> bool {
        (self.flags & FLAG_SKIPPED_FAST) != 0
    }

    #[inline]
    pub fn is_deleted(&self) -> bool {
        (self.flags & FLAG_DELETED) != 0
    }

    #[inline]
    pub fn category(&self) -> FileCategory {
        FileCategory::from_u8(self.category)
    }

    #[inline]
    pub fn metric_size(&self, metric: SizeMetric) -> u64 {
        match metric {
            SizeMetric::Logical => self.size,
            SizeMetric::Allocated => self.allocated,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ExtensionStat {
    pub ext: String,
    pub category: FileCategory,
    pub size: u64,
    pub allocated: u64,
    pub count: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CategoryStat {
    pub size: u64,
    pub allocated: u64,
    pub count: u64,
}

/// Complete, immutable (after finalize) memory-compact disk scan result.
pub struct DiskTree {
    /// Display root path (e.g. `C:\`, `C:\Users`, `\\PC-01\C$`).
    pub root_path: String,
    /// Flat node arena; node `0` is always the scan root.
    pub nodes: Vec<Node>,
    /// Single contiguous UTF-8 filename pool (zero per-file heap allocations!).
    pub names: Vec<u8>,
    /// Interned lowercase extensions (`extensions[0] == ""`).
    pub extensions: Vec<String>,
    ext_lookup: FxHashMap<String, u16>,
    /// Sorted by logical size descending after `finalize()`.
    pub ext_stats: Vec<ExtensionStat>,
    /// Totals per `FileCategory`.
    pub category_stats: [CategoryStat; FileCategory::COUNT],
    /// Top N largest individual file node indices.
    pub largest_files: Vec<u32>,
    /// Volume total capacity (if known via `GetDiskFreeSpaceExW` / NTFS volume info).
    pub volume_total_bytes: Option<u64>,
    /// Volume free bytes (if known).
    pub volume_free_bytes: Option<u64>,
    /// True if `root_path` represents a full volume root (`C:\` or `\\HOST\C$`), eligible for Free/Unaccounted tiles.
    pub is_volume_root: bool,
    /// Total folders where access was denied (non-admin local or restricted remote shares).
    pub access_denied_count: u64,
    /// Total high-file-count system/cache folders skipped in remote Fast Overview mode.
    pub skipped_fast_count: u64,
    /// Name of engine that produced this tree.
    pub engine_name: String,
    /// Elapsed wall-clock scan duration in seconds.
    pub scan_duration_secs: f64,
    /// Optional explanation when elevated NTFS `$MFT` fell back to Win32 (shown in footer tooltip).
    pub fallback_note: Option<String>,
}

impl DiskTree {
    pub fn new(root_path: String, estimated_nodes: usize) -> Self {
        let is_volume_root = detect_is_volume_root(&root_path);
        let mut tree = Self {
            root_path: root_path.clone(),
            nodes: Vec::with_capacity(estimated_nodes.max(1024)),
            names: Vec::with_capacity(estimated_nodes.saturating_mul(20).max(16 * 1024)),
            extensions: vec![String::new()],
            ext_lookup: FxHashMap::default(),
            ext_stats: Vec::new(),
            category_stats: [CategoryStat::default(); FileCategory::COUNT],
            largest_files: Vec::new(),
            volume_total_bytes: None,
            volume_free_bytes: None,
            is_volume_root,
            access_denied_count: 0,
            skipped_fast_count: 0,
            engine_name: String::new(),
            scan_duration_secs: 0.0,
            fallback_note: None,
        };
        // Node 0 is always root
        let display_name = root_path.trim_end_matches('\\');
        let root_label = if display_name.is_empty() {
            root_path.as_str()
        } else {
            display_name
        };
        tree.push_raw_node(NONE, root_label, 0, 0, FLAG_IS_DIR, 0, FileCategory::Folder);
        tree
    }

    #[inline]
    pub fn intern_ext(&mut self, name: &str) -> (u16, FileCategory) {
        let Some(dot) = name.rfind('.') else {
            return (0, FileCategory::Other);
        };
        if dot == 0 || dot + 1 >= name.len() {
            return (0, FileCategory::Other);
        }
        let raw_ext = &name[dot + 1..];
        if raw_ext.len() > 16 || !raw_ext.is_ascii() {
            return (0, FileCategory::Other);
        }
        let mut lower_buf = [0u8; 16];
        for (dst, &src) in lower_buf.iter_mut().zip(raw_ext.as_bytes()) {
            *dst = src.to_ascii_lowercase();
        }
        let lower = std::str::from_utf8(&lower_buf[..raw_ext.len()]).unwrap_or("");
        let cat = FileCategory::from_extension(lower);

        if let Some(&id) = self.ext_lookup.get(lower) {
            return (id, cat);
        }
        if self.extensions.len() >= (u16::MAX as usize) {
            return (0, cat);
        }
        let id = self.extensions.len() as u16;
        let owned = lower.to_owned();
        self.extensions.push(owned.clone());
        self.ext_lookup.insert(owned, id);
        (id, cat)
    }

    /// Push a node whose UTF-8 name bytes ALREADY reside inside `self.names[name_offset..name_offset + name_len]`
    /// (zero-copy fast path for parallel NTFS `$MFT` builder!).
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn push_raw_node_prestored(
        &mut self,
        parent: u32,
        name_offset: u32,
        name_len: u16,
        size: u64,
        allocated: u64,
        flags: u8,
        ext_id: u16,
        category: FileCategory,
        modified_days: u16,
    ) -> u32 {
        let idx = self.nodes.len() as u32;
        self.nodes.push(Node {
            size,
            allocated,
            parent,
            first_child: NONE,
            next_sibling: NONE,
            name_offset,
            file_count: if (flags & FLAG_IS_DIR) == 0 { 1 } else { 0 },
            dir_count: 0,
            name_len,
            ext_id,
            flags,
            category: category as u8,
            modified_days,
        });
        idx
    }

    /// Push a node into the arena without linking sibling pointers yet (used by MFT bulk builder).
    #[inline]
    pub fn push_raw_node(
        &mut self,
        parent: u32,
        name: &str,
        size: u64,
        allocated: u64,
        flags: u8,
        ext_id: u16,
        category: FileCategory,
    ) -> u32 {
        let idx = self.nodes.len() as u32;
        let truncated = truncate_utf8(name, u16::MAX as usize);
        let name_offset = self.names.len() as u32;
        self.names.extend_from_slice(truncated.as_bytes());
        let is_dir = (flags & FLAG_IS_DIR) != 0;
        self.nodes.push(Node {
            size,
            allocated,
            parent,
            first_child: NONE,
            next_sibling: NONE,
            name_offset,
            file_count: if is_dir { 0 } else { 1 },
            dir_count: 0,
            name_len: truncated.len() as u16,
            ext_id,
            flags,
            category: category as u8,
            modified_days: 0,
        });
        idx
    }

    /// Add a file or directory directly under `parent` and link into `parent.first_child`.
    #[inline]
    #[cfg(test)]
    pub fn add_child(
        &mut self,
        parent: u32,
        name: &str,
        size: u64,
        allocated: u64,
        flags: u8,
    ) -> u32 {
        self.add_child_with_mtime(parent, name, size, allocated, flags, 0)
    }

    /// Add a file or directory with its modification timestamp (`days` since 1970-01-01).
    #[inline]
    pub fn add_child_with_mtime(
        &mut self,
        parent: u32,
        name: &str,
        size: u64,
        allocated: u64,
        flags: u8,
        modified_days: u16,
    ) -> u32 {
        let is_dir = (flags & FLAG_IS_DIR) != 0;
        let (ext_id, category) = if is_dir {
            (0, FileCategory::Folder)
        } else {
            self.intern_ext(name)
        };
        let idx = self.push_raw_node(parent, name, size, allocated, flags, ext_id, category);
        self.nodes[idx as usize].modified_days = modified_days;
        if parent != NONE && (parent as usize) < self.nodes.len() {
            let old_head = self.nodes[parent as usize].first_child;
            self.nodes[idx as usize].next_sibling = old_head;
            self.nodes[parent as usize].first_child = idx;
        }
        idx
    }

    #[inline]
    pub fn node_name(&self, idx: u32) -> &str {
        let n = &self.nodes[idx as usize];
        let start = n.name_offset as usize;
        let end = start + n.name_len as usize;
        // Safety: we only push valid UTF-8 slices into `self.names`.
        unsafe { std::str::from_utf8_unchecked(&self.names[start..end]) }
    }

    #[inline]
    pub fn node_ext(&self, idx: u32) -> &str {
        let ext_id = self.nodes[idx as usize].ext_id as usize;
        self.extensions.get(ext_id).map(|s| s.as_str()).unwrap_or("")
    }

    /// Reconstruct full Windows path of `idx` (e.g. `C:\Users\Alex\file.iso` or `\\PC\C$\Windows`).
    pub fn full_path(&self, idx: u32) -> String {
        if idx == 0 || (idx as usize) >= self.nodes.len() {
            return self.root_path.clone();
        }
        let mut chain = Vec::with_capacity(16);
        let mut cur = idx;
        let mut guard = 0usize;
        while cur != 0 && cur != NONE && guard < 256 {
            chain.push(cur);
            cur = self.nodes[cur as usize].parent;
            guard += 1;
        }
        let mut path = self.root_path.clone();
        for &node_id in chain.iter().rev() {
            if !path.ends_with('\\') {
                path.push('\\');
            }
            path.push_str(self.node_name(node_id));
        }
        path
    }

    /// Breadcrumb trail from root (`0`) down to `idx`.
    pub fn breadcrumb_chain(&self, idx: u32) -> Vec<u32> {
        let mut chain = Vec::with_capacity(16);
        let mut cur = idx;
        let mut guard = 0usize;
        while cur != NONE && (cur as usize) < self.nodes.len() && guard < 256 {
            chain.push(cur);
            if cur == 0 {
                break;
            }
            cur = self.nodes[cur as usize].parent;
            guard += 1;
        }
        chain.reverse();
        chain
    }

    /// Relative folder name segments from root (`0`) down to `idx` (excluding root itself).
    /// Used to preserve the user's drilled-down location seamlessly when a live preview swaps to the final tree!
    pub fn name_chain(&self, idx: u32) -> Vec<String> {
        let chain = self.breadcrumb_chain(idx);
        chain
            .into_iter()
            .skip(1)
            .map(|id| self.node_name(id).to_owned())
            .collect()
    }

    /// Resolve a relative folder name chain in this tree, falling back to the deepest matching ancestor.
    pub fn find_node_by_chain(&self, names: &[String]) -> u32 {
        let mut cur = 0u32;
        for seg in names {
            let mut found = None;
            for child in self.children(cur) {
                if self.nodes[child as usize].is_dir() && self.node_name(child).eq_ignore_ascii_case(seg) {
                    found = Some(child);
                    break;
                }
            }
            match found {
                Some(next) => cur = next,
                None => break,
            }
        }
        cur
    }

    /// Iterate direct children of `dir_idx` (already sorted largest-first after `finalize()`).
    #[inline]
    pub fn children(&self, dir_idx: u32) -> ChildIter<'_> {
        let cur = self
            .nodes
            .get(dir_idx as usize)
            .map(|n| n.first_child)
            .unwrap_or(NONE);
        ChildIter {
            nodes: &self.nodes,
            cur,
        }
    }

    /// Compute synthetic `(free_bytes, unaccounted_used_bytes)` for full volume root visualizations.
    /// Returns `(0, 0)` when scanning a subfolder or when volume capacity is unavailable.
    pub fn virtual_volume_blocks(&self, metric: SizeMetric) -> (u64, u64) {
        if !self.is_volume_root {
            return (0, 0);
        }
        let (Some(vol_total), Some(vol_free)) = (self.volume_total_bytes, self.volume_free_bytes)
        else {
            return (0, 0);
        };
        let vol_used = vol_total.saturating_sub(vol_free);
        let scanned = self.nodes.first().map(|n| n.metric_size(metric)).unwrap_or(0);
        let raw_diff = vol_used.saturating_sub(scanned);
        let threshold = (64 * 1024 * 1024u64).max((vol_total as f64 * 0.004) as u64);
        let unaccounted = if raw_diff >= threshold { raw_diff } else { 0 };
        (vol_free, unaccounted)
    }

    /// Approximate RAM footprint of this DiskTree in bytes.
    pub fn memory_usage_bytes(&self) -> usize {
        self.nodes.capacity() * std::mem::size_of::<Node>()
            + self.names.capacity()
            + self.extensions.len() * 32
            + self.ext_stats.len() * std::mem::size_of::<ExtensionStat>()
            + self.largest_files.capacity() * 4
    }

    /// Propagate sizes & counts bottom-up from leaves to root, sort every directory's children
    /// by size descending, and compute extension breakdown + top 150 largest files.
    ///
    /// Uses an explicit iterative BFS topological order so even deeply nested paths (>1000 levels)
    /// NEVER overflow the stack!
    pub fn finalize(&mut self, sort_metric: SizeMetric) {
        let n = self.nodes.len();
        if n == 0 {
            return;
        }

        // 1. Build BFS order starting from root (0)
        let mut order = Vec::with_capacity(n);
        let mut visited = vec![false; n];
        order.push(0u32);
        visited[0] = true;

        let mut head = 0usize;
        while head < order.len() {
            let cur = order[head];
            head += 1;
            let mut child = self.nodes[cur as usize].first_child;
            while child != NONE {
                let ci = child as usize;
                let next = self.nodes[ci].next_sibling;
                if !visited[ci] {
                    visited[ci] = true;
                    order.push(child);
                }
                child = next;
            }
        }

        // Reset directory aggregates before bottom-up summation
        for &idx in &order {
            let node = &mut self.nodes[idx as usize];
            if node.is_dir() {
                node.size = 0;
                node.allocated = 0;
                node.file_count = 0;
                node.dir_count = 0;
            }
        }

        // 2. Bottom-up aggregation (reverse BFS guarantees every child finishes before its parent)
        for &idx in order.iter().rev() {
            let node = self.nodes[idx as usize];
            let parent = node.parent;
            if parent != NONE && parent != idx && (parent as usize) < n {
                let p = &mut self.nodes[parent as usize];
                p.size = p.size.saturating_add(node.size);
                p.allocated = p.allocated.saturating_add(node.allocated);
                p.file_count = p.file_count.saturating_add(node.file_count);
                p.dir_count = p
                    .dir_count
                    .saturating_add(node.dir_count)
                    .saturating_add(if node.is_dir() { 1 } else { 0 });
                if node.modified_days > p.modified_days {
                    p.modified_days = node.modified_days;
                }
            }
        }

        // 3. Sort children of every directory by chosen metric descending
        self.sort_children_by(sort_metric);

        // 4. Compute extension statistics, category stats, and top-150 largest files
        self.compute_analytics();

        // 5. Return over-allocated growth capacity back to Windows immediately after scanning
        self.nodes.shrink_to_fit();
        self.names.shrink_to_fit();
    }

    /// Re-sort all directory child lists when user toggles Logical vs Allocated size metric.
    pub fn sort_children_by(&mut self, metric: SizeMetric) {
        let mut scratch: Vec<u32> = Vec::with_capacity(256);
        let n = self.nodes.len();
        for dir_idx in 0..n {
            if !self.nodes[dir_idx].is_dir() {
                continue;
            }
            let first = self.nodes[dir_idx].first_child;
            if first == NONE {
                continue;
            }
            // Fast path: 1 child doesn't need sorting
            if self.nodes[first as usize].next_sibling == NONE {
                continue;
            }

            scratch.clear();
            let mut cur = first;
            while cur != NONE {
                scratch.push(cur);
                cur = self.nodes[cur as usize].next_sibling;
            }

            let nodes_ref = &self.nodes;
            scratch.sort_unstable_by(|&a, &b| {
                let sa = nodes_ref[a as usize].metric_size(metric);
                let sb = nodes_ref[b as usize].metric_size(metric);
                sb.cmp(&sa)
                    .then_with(|| nodes_ref[b as usize].size.cmp(&nodes_ref[a as usize].size))
            });

            self.nodes[dir_idx].first_child = scratch[0];
            for pair in scratch.windows(2) {
                self.nodes[pair[0] as usize].next_sibling = pair[1];
            }
            if let Some(&last) = scratch.last() {
                self.nodes[last as usize].next_sibling = NONE;
            }
        }
    }

    /// Unlink and zero out a deleted node and all of its descendants, then recompute global analytics
    /// (`category_stats`, `largest_files`, `ext_stats`) so every view stays 100% consistent.
    pub fn mark_subtree_deleted(&mut self, root_id: u32) {
        if root_id == 0 || (root_id as usize) >= self.nodes.len() {
            return;
        }
        let parent_id = self.nodes[root_id as usize].parent;
        let del_size = self.nodes[root_id as usize].size;
        let del_alloc = self.nodes[root_id as usize].allocated;
        let del_files = self.nodes[root_id as usize].file_count;
        let del_dirs = self.nodes[root_id as usize].dir_count
            + if self.nodes[root_id as usize].is_dir() { 1 } else { 0 };

        // 1. Unlink `root_id` from parent's child linked list so it disappears cleanly from all views
        if parent_id != NONE && (parent_id as usize) < self.nodes.len() {
            let mut prev = NONE;
            let mut cur = self.nodes[parent_id as usize].first_child;
            while cur != NONE {
                let next = self.nodes[cur as usize].next_sibling;
                if cur == root_id {
                    if prev == NONE {
                        self.nodes[parent_id as usize].first_child = next;
                    } else {
                        self.nodes[prev as usize].next_sibling = next;
                    }
                    self.nodes[root_id as usize].next_sibling = NONE;
                    break;
                }
                prev = cur;
                cur = next;
            }
        }

        // 2. Mark entire deleted subtree `FLAG_DELETED` and zero sizes/counts
        let mut stack = vec![root_id];
        while let Some(id) = stack.pop() {
            let mut ch = self.nodes[id as usize].first_child;
            while ch != NONE {
                let next = self.nodes[ch as usize].next_sibling;
                stack.push(ch);
                ch = next;
            }
            let n = &mut self.nodes[id as usize];
            n.flags |= FLAG_DELETED;
            n.size = 0;
            n.allocated = 0;
            n.file_count = 0;
            n.dir_count = 0;
            n.first_child = NONE;
        }

        // 3. Propagate size/count delta up ancestor chain
        let mut cur = parent_id;
        let mut guard = 0;
        while cur != NONE && guard < 256 {
            let p = &mut self.nodes[cur as usize];
            p.size = p.size.saturating_sub(del_size);
            p.allocated = p.allocated.saturating_sub(del_alloc);
            p.file_count = p.file_count.saturating_sub(del_files);
            p.dir_count = p.dir_count.saturating_sub(del_dirs);
            cur = p.parent;
            guard += 1;
        }

        self.compute_analytics();
    }

    /// Splice a freshly scanned `sub_tree` cleanly into existing directory `target_id` in-place.
    /// Marks replaced descendants `FLAG_DELETED`, copies new children under `target_id`, propagates
    /// exact size/count/mtime deltas up the ancestor chain, automatically compacts dead arena nodes
    /// if repeated refreshes accumulate >25% garbage, re-sorts affected branches, and refreshes analytics!
    /// Returns `Some(old_to_new)` node-ID remap table when compaction occurred, else `None`.
    pub fn replace_subtree(
        &mut self,
        target_id: u32,
        sub_tree: &DiskTree,
        sort_metric: SizeMetric,
    ) -> Option<Vec<u32>> {
        if (target_id as usize) >= self.nodes.len() || !self.nodes[target_id as usize].is_dir() {
            return None;
        }
        if sub_tree.nodes.is_empty() {
            return None;
        }

        let old_size = self.nodes[target_id as usize].size;
        let old_alloc = self.nodes[target_id as usize].allocated;
        let old_files = self.nodes[target_id as usize].file_count;
        let old_dirs = self.nodes[target_id as usize].dir_count;
        let was_skipped_fast = self.nodes[target_id as usize].is_skipped_fast();

        // 1. Mark all existing descendants under `target_id` as deleted (keep `target_id` itself!)
        let mut del_stack = Vec::new();
        let mut ch = self.nodes[target_id as usize].first_child;
        while ch != NONE {
            let next = self.nodes[ch as usize].next_sibling;
            del_stack.push(ch);
            ch = next;
        }
        self.nodes[target_id as usize].first_child = NONE;

        let mut removed_skipped_fast: u64 = if was_skipped_fast { 1 } else { 0 };
        while let Some(id) = del_stack.pop() {
            let mut sub_ch = self.nodes[id as usize].first_child;
            while sub_ch != NONE {
                let next = self.nodes[sub_ch as usize].next_sibling;
                del_stack.push(sub_ch);
                sub_ch = next;
            }
            let n = &mut self.nodes[id as usize];
            if n.is_skipped_fast() {
                removed_skipped_fast += 1;
            }
            n.flags |= FLAG_DELETED;
            n.size = 0;
            n.allocated = 0;
            n.file_count = 0;
            n.dir_count = 0;
            n.first_child = NONE;
        }

        // 2. Copy all nodes under `sub_tree` root (0) into `self` rooted at `target_id`
        self.nodes.reserve(sub_tree.nodes.len().saturating_sub(1));
        self.names.reserve(sub_tree.names.len());
        let mut copy_stack: Vec<(u32, u32)> = Vec::with_capacity(64);
        copy_stack.push((0, target_id));

        while let Some((src_parent, dst_parent)) = copy_stack.pop() {
            // Collect children in order so we preserve sorted descending sibling order cleanly
            let mut src_children: Vec<u32> = Vec::new();
            let mut sc = sub_tree.nodes[src_parent as usize].first_child;
            while sc != NONE {
                let sn = &sub_tree.nodes[sc as usize];
                if !sn.is_deleted() {
                    src_children.push(sc);
                }
                sc = sn.next_sibling;
            }
            // Push in reverse since `add_child` prepends to `first_child`!
            for &src_child in src_children.iter().rev() {
                let sn = sub_tree.nodes[src_child as usize];
                let name = sub_tree.node_name(src_child);
                let dst_child = self.add_child_with_mtime(
                    dst_parent,
                    name,
                    sn.size,
                    sn.allocated,
                    sn.flags,
                    sn.modified_days,
                );
                let dn = &mut self.nodes[dst_child as usize];
                dn.file_count = sn.file_count;
                dn.dir_count = sn.dir_count;
                if sn.is_dir() && sn.first_child != NONE {
                    copy_stack.push((src_child, dst_child));
                }
            }
        }

        // 3. Update `target_id`'s own totals & flags from `sub_tree.nodes[0]`
        let sub_root = sub_tree.nodes[0];
        {
            let tn = &mut self.nodes[target_id as usize];
            tn.size = sub_root.size;
            tn.allocated = sub_root.allocated;
            tn.file_count = sub_root.file_count;
            tn.dir_count = sub_root.dir_count;
            if sub_root.modified_days > 0 {
                tn.modified_days = sub_root.modified_days;
            }
            tn.flags &= !(FLAG_SKIPPED_FAST | FLAG_ACCESS_DENIED);
        }
        self.skipped_fast_count = self
            .skipped_fast_count
            .saturating_sub(removed_skipped_fast)
            .saturating_add(sub_tree.skipped_fast_count);

        // 4. Propagate exact signed deltas & latest mtime up the ancestor chain (`target_id.parent -> ... -> 0`)
        let mut cur = self.nodes[target_id as usize].parent;
        let mut guard = 0;
        while cur != NONE && (cur as usize) < self.nodes.len() && guard < 256 {
            let p = &mut self.nodes[cur as usize];
            p.size = p.size.saturating_sub(old_size).saturating_add(sub_root.size);
            p.allocated = p
                .allocated
                .saturating_sub(old_alloc)
                .saturating_add(sub_root.allocated);
            p.file_count = p
                .file_count
                .saturating_sub(old_files)
                .saturating_add(sub_root.file_count);
            p.dir_count = p
                .dir_count
                .saturating_sub(old_dirs)
                .saturating_add(sub_root.dir_count);
            if sub_root.modified_days > p.modified_days {
                p.modified_days = sub_root.modified_days;
            }
            cur = p.parent;
            guard += 1;
        }

        // 5. Compact dead `FLAG_DELETED` nodes automatically so repeated folder rescans never bloat RAM!
        let dead_count = self.nodes.iter().filter(|n| n.is_deleted()).count();
        let remap = if dead_count >= 4_096 && dead_count * 4 >= self.nodes.len() {
            Some(self.compact_deleted())
        } else {
            None
        };

        self.sort_children_by(sort_metric);
        self.compute_analytics();
        remap
    }

    /// Compact out `FLAG_DELETED` nodes & reclaim dead string bytes in O(N), returning an `old_to_new` ID map.
    pub fn compact_deleted(&mut self) -> Vec<u32> {
        let old_len = self.nodes.len();
        let mut remap = vec![NONE; old_len];
        let mut new_nodes = Vec::with_capacity(old_len);
        let mut new_names = Vec::with_capacity(self.names.len());

        for (old_idx, node) in self.nodes.iter().enumerate() {
            if old_idx != 0 && node.is_deleted() {
                continue;
            }
            let new_idx = new_nodes.len() as u32;
            remap[old_idx] = new_idx;
            let s = node.name_offset as usize;
            let e = s + node.name_len as usize;
            let new_off = new_names.len() as u32;
            if e <= self.names.len() {
                new_names.extend_from_slice(&self.names[s..e]);
            }
            let mut copy = *node;
            copy.name_offset = new_off;
            new_nodes.push(copy);
        }

        for node in &mut new_nodes {
            if node.parent != NONE {
                node.parent = remap.get(node.parent as usize).copied().unwrap_or(NONE);
            }
            if node.first_child != NONE {
                node.first_child = remap
                    .get(node.first_child as usize)
                    .copied()
                    .unwrap_or(NONE);
            }
            if node.next_sibling != NONE {
                node.next_sibling = remap
                    .get(node.next_sibling as usize)
                    .copied()
                    .unwrap_or(NONE);
            }
        }

        new_nodes.shrink_to_fit();
        new_names.shrink_to_fit();
        self.nodes = new_nodes;
        self.names = new_names;
        remap
    }

    /// Compute exact file-category totals strictly within subtree `scope_root`.
    pub fn scoped_category_stats(&self, scope_root: u32) -> [CategoryStat; FileCategory::COUNT] {
        if scope_root == 0 || (scope_root as usize) >= self.nodes.len() {
            return self.category_stats;
        }
        let mut stats = [CategoryStat::default(); FileCategory::COUNT];
        let mut stack = vec![scope_root];
        while let Some(cur) = stack.pop() {
            let mut ch = self.nodes[cur as usize].first_child;
            while ch != NONE {
                let n = &self.nodes[ch as usize];
                if !n.is_deleted() {
                    if n.is_dir() {
                        stack.push(ch);
                    } else {
                        let c = (n.category as usize).min(FileCategory::COUNT - 1);
                        stats[c].size = stats[c].size.saturating_add(n.size);
                        stats[c].allocated = stats[c].allocated.saturating_add(n.allocated);
                        stats[c].count += 1;
                    }
                }
                ch = n.next_sibling;
            }
        }
        stats
    }

    fn compute_analytics(&mut self) {
        let ext_len = self.extensions.len();
        let mut ext_sizes = vec![0u64; ext_len];
        let mut ext_alloc = vec![0u64; ext_len];
        let mut ext_counts = vec![0u64; ext_len];
        let mut ext_cats = vec![FileCategory::Other; ext_len];
        let mut cat_stats = [CategoryStat::default(); FileCategory::COUNT];

        // Maintain top 150 largest files with a min-threshold to keep scanning O(N)
        const TOP_N: usize = 150;
        let mut top: Vec<(u64, u32)> = Vec::with_capacity(TOP_N + 64);
        let mut min_top_size: u64 = 0;

        for (i, node) in self.nodes.iter().enumerate() {
            if node.is_dir() || node.is_deleted() {
                continue;
            }
            let eid = node.ext_id as usize;
            if eid < ext_len {
                ext_sizes[eid] = ext_sizes[eid].saturating_add(node.size);
                ext_alloc[eid] = ext_alloc[eid].saturating_add(node.allocated);
                ext_counts[eid] += 1;
                ext_cats[eid] = node.category();
            }

            let c = (node.category as usize).min(FileCategory::COUNT - 1);
            cat_stats[c].size = cat_stats[c].size.saturating_add(node.size);
            cat_stats[c].allocated = cat_stats[c].allocated.saturating_add(node.allocated);
            cat_stats[c].count += 1;

            if node.size > min_top_size || top.len() < TOP_N {
                top.push((node.size, i as u32));
                if top.len() >= TOP_N + 64 {
                    top.sort_unstable_by(|a, b| b.0.cmp(&a.0));
                    top.truncate(TOP_N);
                    min_top_size = top.last().map(|x| x.0).unwrap_or(0);
                }
            }
        }

        top.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        top.truncate(TOP_N);
        self.largest_files = top.into_iter().map(|(_, id)| id).collect();
        self.category_stats = cat_stats;

        let mut stats = Vec::with_capacity(ext_len);
        for eid in 0..ext_len {
            if ext_counts[eid] == 0 {
                continue;
            }
            let ext_name = if eid == 0 {
                "(без расш.)".to_owned()
            } else {
                format!(".{}", self.extensions[eid])
            };
            stats.push(ExtensionStat {
                ext: ext_name,
                category: ext_cats[eid],
                size: ext_sizes[eid],
                allocated: ext_alloc[eid],
                count: ext_counts[eid],
            });
        }
        stats.sort_unstable_by(|a, b| b.size.cmp(&a.size));
        self.ext_stats = stats;
    }

    /// Fast smart search within subtree `scope_root`.
    /// Supports combined tokens: `*.iso`, `>500MB`, `<10KB`, `age<7d`, `age>1y`, `-Windows`, and substrings!
    pub fn search_in_subtree(
        &self,
        scope_root: u32,
        query: &str,
        metric: SizeMetric,
        limit: usize,
    ) -> Vec<u32> {
        let parsed = ParsedQuery::parse(query);
        if parsed.is_empty() {
            return Vec::new();
        }
        let today = today_epoch_days();

        let mut matches = Vec::with_capacity(256);
        let mut stack = vec![scope_root];
        while let Some(cur) = stack.pop() {
            let mut child = self.nodes[cur as usize].first_child;
            while child != NONE {
                let node = &self.nodes[child as usize];
                if !node.is_deleted() {
                    if parsed.matches_node(self, child, metric, today) {
                        matches.push(child);
                    }
                    if node.is_dir() && !parsed.is_excluded_dir(self.node_name(child)) {
                        stack.push(child);
                    }
                }
                child = node.next_sibling;
            }
        }
        matches.sort_unstable_by(|&a, &b| {
            self.nodes[b as usize]
                .metric_size(metric)
                .cmp(&self.nodes[a as usize].metric_size(metric))
        });
        matches.truncate(limit);
        matches
    }

    /// Compute Top-N largest files and Top-80 file extensions strictly inside subtree `scope_root`.
    pub fn scoped_top_files_and_exts(
        &self,
        scope_root: u32,
        metric: SizeMetric,
        top_limit: usize,
    ) -> (Vec<u32>, Vec<ExtensionStat>) {
        if scope_root == 0 || (scope_root as usize) >= self.nodes.len() {
            return (self.largest_files.clone(), self.ext_stats.clone());
        }

        let ext_len = self.extensions.len();
        let mut ext_sizes = vec![0u64; ext_len];
        let mut ext_alloc = vec![0u64; ext_len];
        let mut ext_counts = vec![0u64; ext_len];
        let mut ext_cats = vec![FileCategory::Other; ext_len];

        let mut top: Vec<(u64, u32)> = Vec::with_capacity(top_limit + 64);
        let mut min_top = 0u64;

        let mut stack = vec![scope_root];
        while let Some(cur) = stack.pop() {
            let mut ch = self.nodes[cur as usize].first_child;
            while ch != NONE {
                let node = &self.nodes[ch as usize];
                if !node.is_deleted() {
                    if node.is_dir() {
                        stack.push(ch);
                    } else {
                        let eid = node.ext_id as usize;
                        if eid < ext_len {
                            ext_sizes[eid] = ext_sizes[eid].saturating_add(node.size);
                            ext_alloc[eid] = ext_alloc[eid].saturating_add(node.allocated);
                            ext_counts[eid] += 1;
                            ext_cats[eid] = node.category();
                        }
                        let sz = node.metric_size(metric);
                        if sz > min_top || top.len() < top_limit {
                            top.push((sz, ch));
                            if top.len() >= top_limit + 64 {
                                top.sort_unstable_by(|a, b| b.0.cmp(&a.0));
                                top.truncate(top_limit);
                                min_top = top.last().map(|x| x.0).unwrap_or(0);
                            }
                        }
                    }
                }
                ch = node.next_sibling;
            }
        }

        top.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        top.truncate(top_limit);
        let files = top.into_iter().map(|(_, id)| id).collect();

        let mut stats = Vec::new();
        for eid in 0..ext_len {
            if ext_counts[eid] == 0 {
                continue;
            }
            let ext_name = if eid == 0 {
                "(без расш.)".to_owned()
            } else {
                format!(".{}", self.extensions[eid])
            };
            stats.push(ExtensionStat {
                ext: ext_name,
                category: ext_cats[eid],
                size: ext_sizes[eid],
                allocated: ext_alloc[eid],
                count: ext_counts[eid],
            });
        }
        stats.sort_unstable_by(|a, b| {
            let sa = match metric {
                SizeMetric::Logical => a.size,
                SizeMetric::Allocated => a.allocated,
            };
            let sb = match metric {
                SizeMetric::Logical => b.size,
                SizeMetric::Allocated => b.allocated,
            };
            sb.cmp(&sa)
        });
        stats.truncate(80);
        (files, stats)
    }

    /// Export immediate children (or top items) under `scope_root` to CSV text.
    pub fn export_csv(&self, scope_root: u32, metric: SizeMetric) -> String {
        let mut out = String::from("Path,Type,LogicalBytes,AllocatedBytes,Files,Folders,Percent\n");
        let total = self.nodes[scope_root as usize].metric_size(metric).max(1) as f64;
        for child in self.children(scope_root) {
            let n = &self.nodes[child as usize];
            let p = self.full_path(child).replace('"', "\"\"");
            let kind = if n.is_dir() { "Folder" } else { "File" };
            let pct = (n.metric_size(metric) as f64 / total) * 100.0;
            out.push_str(&format!(
                "\"{p}\",{kind},{},{},{},{},{pct:.2}\n",
                n.size, n.allocated, n.file_count, n.dir_count
            ));
        }
        out
    }
}

/// Compact, focused snapshot extracted directly from the live scanning `DiskTree` arena.
/// Works at unlimited folder depth and never starves on huge folders (e.g. `WinSxS` with 25K+ subdirs).
pub struct LiveSnapshot {
    pub tree: Box<DiskTree>,
    /// Parallel to `tree.nodes`: permanent node index in the live backing `DiskTree`.
    pub snap_to_source: Vec<u32>,
    /// Snapshot node index corresponding to the requested `focus_source_id`.
    pub focus_snap_id: u32,
}

impl DiskTree {
    /// Extract a fast, focused live snapshot centered on `focus_source_id` (any depth!) without
    /// cloning the entire multi-million-node arena. Typically copies 500-3,500 nodes in < 0.4 ms.
    pub fn build_live_snapshot(
        &self,
        focus_source_id: u32,
        expanded_source_ids: &HashSet<u32>,
        metric: SizeMetric,
        elapsed_secs: f64,
        engine_label: &str,
    ) -> LiveSnapshot {
        let focus = if (focus_source_id as usize) < self.nodes.len()
            && self.nodes[focus_source_id as usize].is_dir()
        {
            focus_source_id
        } else {
            0
        };

        let mut snap = DiskTree::new(self.root_path.clone(), 2048);
        if let Some(src_root) = self.nodes.first() {
            snap.nodes[0].size = src_root.size;
            snap.nodes[0].allocated = src_root.allocated;
            snap.nodes[0].file_count = src_root.file_count;
            snap.nodes[0].dir_count = src_root.dir_count;
            snap.nodes[0].flags = src_root.flags;
            snap.nodes[0].modified_days = src_root.modified_days;
        }
        snap.volume_total_bytes = self.volume_total_bytes;
        snap.volume_free_bytes = self.volume_free_bytes;
        snap.is_volume_root = self.is_volume_root;
        snap.access_denied_count = self.access_denied_count;
        snap.skipped_fast_count = self.skipped_fast_count;
        snap.category_stats = self.category_stats;
        snap.engine_name = format!("{engine_label} (в реальном времени)");
        snap.scan_duration_secs = elapsed_secs;

        let mut source_to_snap: FxHashMap<u32, u32> = FxHashMap::default();
        source_to_snap.insert(0, 0);
        let mut snap_to_source: Vec<u32> = Vec::with_capacity(2048);
        snap_to_source.push(0);

        let ensure_node = |snap: &mut DiskTree,
                           source_to_snap: &mut FxHashMap<u32, u32>,
                           snap_to_source: &mut Vec<u32>,
                           src_id: u32,
                           snap_parent: u32|
         -> u32 {
            if let Some(&existing) = source_to_snap.get(&src_id) {
                return existing;
            }
            let src = self.nodes[src_id as usize];
            let name = self.node_name(src_id);
            let snap_id = snap.add_child_with_mtime(
                snap_parent,
                name,
                src.size,
                src.allocated,
                src.flags,
                src.modified_days,
            );
            snap.nodes[snap_id as usize].file_count = src.file_count;
            snap.nodes[snap_id as usize].dir_count = src.dir_count;
            source_to_snap.insert(src_id, snap_id);
            snap_to_source.push(src_id);
            snap_id
        };

        let ensure_chain = |snap: &mut DiskTree,
                            source_to_snap: &mut FxHashMap<u32, u32>,
                            snap_to_source: &mut Vec<u32>,
                            target_src: u32|
         -> u32 {
            let chain = self.breadcrumb_chain(target_src);
            let mut prev_snap = 0u32;
            for &sid in chain.iter().skip(1) {
                prev_snap = ensure_node(snap, source_to_snap, snap_to_source, sid, prev_snap);
            }
            prev_snap
        };

        // 1. Always include the full breadcrumb path from root (0) down to `focus` at ANY depth
        let focus_snap_id = ensure_chain(&mut snap, &mut source_to_snap, &mut snap_to_source, focus);

        // Scratch buffer reused across partial top-K child extractions (O(N), handles 27K WinSxS subdirs in ~0.15ms)
        let mut child_buf: Vec<(u32, u64, u64, bool)> = Vec::with_capacity(256);

        let mut copy_top_children = |snap: &mut DiskTree,
                                     source_to_snap: &mut FxHashMap<u32, u32>,
                                     snap_to_source: &mut Vec<u32>,
                                     src_dir: u32,
                                     snap_dir: u32,
                                     limit: usize|
         -> Vec<(u32, u32, u64)> {
            child_buf.clear();
            for cid in self.children(src_dir) {
                let n = &self.nodes[cid as usize];
                child_buf.push((cid, n.metric_size(metric), n.size, n.is_dir()));
            }
            if child_buf.is_empty() {
                return Vec::new();
            }
            let cmp_desc = |a: &(u32, u64, u64, bool), b: &(u32, u64, u64, bool)| {
                b.1.cmp(&a.1)
                    .then_with(|| b.2.cmp(&a.2))
                    .then_with(|| b.3.cmp(&a.3))
                    .then_with(|| a.0.cmp(&b.0))
            };
            if child_buf.len() > limit {
                child_buf.select_nth_unstable_by(limit, cmp_desc);
                child_buf.truncate(limit);
            }
            child_buf.sort_unstable_by(cmp_desc);

            let mut copied_dirs = Vec::new();
            for &(cid, msz, _lsz, is_dir) in &child_buf {
                let csnap = ensure_node(snap, source_to_snap, snap_to_source, cid, snap_dir);
                if is_dir {
                    copied_dirs.push((cid, csnap, msz));
                }
            }
            copied_dirs
        };

        // 2. Populate 3 rich levels under `focus` (covers Treemap 1x/2x/3x + Sunburst rings + full sidebar!)
        let lvl1_dirs = copy_top_children(
            &mut snap,
            &mut source_to_snap,
            &mut snap_to_source,
            focus,
            focus_snap_id,
            200,
        );

        let mut lvl2_candidates: Vec<(u32, u32, u64)> = Vec::with_capacity(128);
        for &(d1_src, d1_snap, d1_sz) in lvl1_dirs.iter().take(40) {
            if d1_sz == 0 {
                break;
            }
            let d2_dirs = copy_top_children(
                &mut snap,
                &mut source_to_snap,
                &mut snap_to_source,
                d1_src,
                d1_snap,
                45,
            );
            for d2 in d2_dirs.into_iter().take(6) {
                if d2.2 > 0 {
                    lvl2_candidates.push(d2);
                }
            }
        }
        lvl2_candidates.sort_unstable_by(|a, b| b.2.cmp(&a.2));
        for &(d2_src, d2_snap, _) in lvl2_candidates.iter().take(24) {
            let _ = copy_top_children(
                &mut snap,
                &mut source_to_snap,
                &mut snap_to_source,
                d2_src,
                d2_snap,
                20,
            );
        }

        // 3. Populate any user-expanded directories in the left tree sidebar
        for &exp_src in expanded_source_ids.iter().take(32) {
            if (exp_src as usize) < self.nodes.len() && self.nodes[exp_src as usize].is_dir() {
                let exp_snap =
                    ensure_chain(&mut snap, &mut source_to_snap, &mut snap_to_source, exp_src);
                let _ = copy_top_children(
                    &mut snap,
                    &mut source_to_snap,
                    &mut snap_to_source,
                    exp_src,
                    exp_snap,
                    80,
                );
            }
        }

        // 4. Keep root's top children available when drilled down (quick context & Up navigation)
        if focus != 0 {
            let _ = copy_top_children(
                &mut snap,
                &mut source_to_snap,
                &mut snap_to_source,
                0,
                0,
                32,
            );
        }

        snap.sort_children_by(metric);
        snap.compute_live_top_files_and_exts(metric);

        LiveSnapshot {
            tree: Box::new(snap),
            snap_to_source,
            focus_snap_id,
        }
    }

    /// Populate `largest_files` and `ext_stats` for a compact live snapshot without overwriting
    /// `category_stats` (which holds exact live totals across the entire scanned drive).
    fn compute_live_top_files_and_exts(&mut self, metric: SizeMetric) {
        let ext_len = self.extensions.len();
        let mut ext_sizes = vec![0u64; ext_len];
        let mut ext_alloc = vec![0u64; ext_len];
        let mut ext_counts = vec![0u64; ext_len];
        let mut ext_cats = vec![FileCategory::Other; ext_len];

        let mut files: Vec<(u64, u32)> = Vec::with_capacity(128);
        for (i, node) in self.nodes.iter().enumerate() {
            if node.is_dir() {
                continue;
            }
            let eid = node.ext_id as usize;
            if eid < ext_len {
                ext_sizes[eid] = ext_sizes[eid].saturating_add(node.size);
                ext_alloc[eid] = ext_alloc[eid].saturating_add(node.allocated);
                ext_counts[eid] += 1;
                ext_cats[eid] = node.category();
            }
            let sz = node.metric_size(metric);
            if sz > 0 {
                files.push((sz, i as u32));
            }
        }

        files.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        files.truncate(150);
        self.largest_files = files.into_iter().map(|(_, id)| id).collect();

        let mut stats = Vec::with_capacity(ext_len);
        for eid in 0..ext_len {
            if ext_counts[eid] == 0 {
                continue;
            }
            let ext_name = if eid == 0 {
                "(без расш.)".to_owned()
            } else {
                format!(".{}", self.extensions[eid])
            };
            stats.push(ExtensionStat {
                ext: ext_name,
                category: ext_cats[eid],
                size: ext_sizes[eid],
                allocated: ext_alloc[eid],
                count: ext_counts[eid],
            });
        }
        stats.sort_unstable_by(|a, b| {
            let sa = match metric {
                SizeMetric::Logical => a.size,
                SizeMetric::Allocated => a.allocated,
            };
            let sb = match metric {
                SizeMetric::Logical => b.size,
                SizeMetric::Allocated => b.allocated,
            };
            sb.cmp(&sa)
        });
        self.ext_stats = stats;
    }
}

pub struct ChildIter<'a> {
    nodes: &'a [Node],
    cur: u32,
}

impl<'a> Iterator for ChildIter<'a> {
    type Item = u32;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.cur == NONE {
            return None;
        }
        let id = self.cur;
        self.cur = self.nodes[id as usize].next_sibling;
        Some(id)
    }
}

/// Smart power-filter query supporting combined tokens:
/// `>500MB`, `<10KB`, `age<7d`, `age>1y`, `*.iso`, `-Windows`, and plain substrings.
#[derive(Clone, Debug, Default)]
pub struct ParsedQuery {
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub min_age_days: Option<u16>,
    pub max_age_days: Option<u16>,
    pub exts: Vec<String>,
    pub includes: Vec<String>,
    pub excludes: Vec<String>,
}

impl ParsedQuery {
    pub fn parse(raw: &str) -> Self {
        let mut q = Self::default();
        for tok in raw.split_whitespace() {
            let low = tok.to_lowercase();
            if let Some(rest) = low.strip_prefix("age>=").or_else(|| low.strip_prefix("age>")) {
                if let Some(days) = parse_age_days(rest) {
                    q.min_age_days = Some(days);
                    continue;
                }
            }
            if let Some(rest) = low.strip_prefix("age<=").or_else(|| low.strip_prefix("age<")) {
                if let Some(days) = parse_age_days(rest) {
                    q.max_age_days = Some(days);
                    continue;
                }
            }
            if let Some(rest) = low.strip_prefix(">=").or_else(|| low.strip_prefix('>')) {
                if let Some(bytes) = parse_size_bytes(rest) {
                    q.min_size = Some(bytes);
                    continue;
                }
            }
            if let Some(rest) = low.strip_prefix("<=").or_else(|| low.strip_prefix('<')) {
                if let Some(bytes) = parse_size_bytes(rest) {
                    q.max_size = Some(bytes);
                    continue;
                }
            }
            if let Some(ext) = low.strip_prefix("*.") {
                if !ext.is_empty() {
                    q.exts.push(ext.to_owned());
                    continue;
                }
            }
            if let Some(exc) = low.strip_prefix('-') {
                if exc.len() >= 2 {
                    q.excludes.push(exc.to_owned());
                    continue;
                }
            }
            if !low.is_empty() {
                q.includes.push(low);
            }
        }
        q
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.min_size.is_none()
            && self.max_size.is_none()
            && self.min_age_days.is_none()
            && self.max_age_days.is_none()
            && self.exts.is_empty()
            && self.includes.is_empty()
            && self.excludes.is_empty()
    }

    #[inline]
    pub fn has_file_only_filter(&self) -> bool {
        self.min_size.is_some()
            || self.max_size.is_some()
            || self.min_age_days.is_some()
            || self.max_age_days.is_some()
            || !self.exts.is_empty()
    }

    #[inline]
    pub fn is_excluded_dir(&self, name: &str) -> bool {
        if self.excludes.is_empty() {
            return false;
        }
        let low = name.to_lowercase();
        self.excludes.iter().any(|ex| low.contains(ex))
    }

    pub fn matches_node(
        &self,
        tree: &DiskTree,
        node_id: u32,
        metric: SizeMetric,
        today: u16,
    ) -> bool {
        if self.is_empty() || (node_id as usize) >= tree.nodes.len() {
            return true;
        }
        let node = &tree.nodes[node_id as usize];
        if node.is_dir() && self.has_file_only_filter() {
            return false;
        }

        let sz = node.metric_size(metric);
        if let Some(min_b) = self.min_size {
            if sz < min_b {
                return false;
            }
        }
        if let Some(max_b) = self.max_size {
            if sz > max_b {
                return false;
            }
        }
        if self.min_age_days.is_some() || self.max_age_days.is_some() {
            if node.modified_days == 0 {
                return false;
            }
            let age = today.saturating_sub(node.modified_days);
            if let Some(min_a) = self.min_age_days {
                if age < min_a {
                    return false;
                }
            }
            if let Some(max_a) = self.max_age_days {
                if age > max_a {
                    return false;
                }
            }
        }
        if !self.exts.is_empty() {
            let ext = tree.node_ext(node_id);
            if !self.exts.iter().any(|e| e == ext) {
                return false;
            }
        }
        if !self.excludes.is_empty() {
            let low_path = tree.full_path(node_id).to_lowercase();
            if self.excludes.iter().any(|ex| low_path.contains(ex)) {
                return false;
            }
        }
        if !self.includes.is_empty() {
            let low_name = tree.node_name(node_id).to_lowercase();
            if !self.includes.iter().all(|inc| low_name.contains(inc)) {
                return false;
            }
        }
        true
    }
}

fn parse_size_bytes(s: &str) -> Option<u64> {
    let split = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let num: f64 = s[..split].parse().ok()?;
    let unit = s[split..].trim();
    let mult: f64 = match unit {
        "" | "b" | "б" => 1.0,
        "k" | "kb" | "к" | "кб" => 1024.0,
        "m" | "mb" | "м" | "мб" => 1024.0 * 1024.0,
        "g" | "gb" | "г" | "гб" => 1024.0 * 1024.0 * 1024.0,
        "t" | "tb" | "т" | "тб" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    if num.is_finite() && num >= 0.0 {
        Some((num * mult) as u64)
    } else {
        None
    }
}

fn parse_age_days(s: &str) -> Option<u16> {
    let split = s
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(s.len());
    let num: u32 = s[..split].parse().ok()?;
    let unit = s[split..].trim();
    let mult: u32 = match unit {
        "" | "d" | "д" => 1,
        "w" | "н" => 7,
        "m" | "mo" | "м" => 30,
        "y" | "г" => 365,
        _ => return None,
    };
    Some(num.saturating_mul(mult).min(u16::MAX as u32) as u16)
}

/// Lightweight RAM-only baseline snapshot for Before/After ("Было / Стало") diff comparisons!
/// Stores compact 64-bit path hashes -> byte sizes (~300-600 KB in RAM, 0 bytes on disk).
pub struct DiffSnapshot {
    pub root_path: String,
    pub root_size: u64,
    pub metric: SizeMetric,
    path_sizes: FxHashMap<u64, u64>,
}

impl DiffSnapshot {
    pub fn capture(tree: &DiskTree, metric: SizeMetric) -> Self {
        let mut map = FxHashMap::default();
        let root_size = tree.nodes.first().map(|n| n.metric_size(metric)).unwrap_or(0);
        const MAX_ENTRIES: usize = 40_000;
        let mut stack: Vec<(u32, u64)> = Vec::with_capacity(256);
        stack.push((0, hash_segment(0, "")));
        map.insert(hash_segment(0, ""), root_size);

        while let Some((nid, parent_hash)) = stack.pop() {
            if map.len() >= MAX_ENTRIES {
                break;
            }
            for cid in tree.children(nid) {
                let n = &tree.nodes[cid as usize];
                if n.is_deleted() {
                    continue;
                }
                let sz = n.metric_size(metric);
                if n.is_dir() || sz >= 1024 * 1024 {
                    let h = hash_segment(parent_hash, tree.node_name(cid));
                    map.insert(h, sz);
                    if n.is_dir() && map.len() < MAX_ENTRIES {
                        stack.push((cid, h));
                    }
                }
            }
        }

        Self {
            root_path: tree.root_path.clone(),
            root_size,
            metric,
            path_sizes: map,
        }
    }

    pub fn matches_root(&self, root_path: &str) -> bool {
        self.root_path.eq_ignore_ascii_case(root_path)
    }

    pub fn entry_count(&self) -> usize {
        self.path_sizes.len()
    }

    /// Exact byte delta (`current - baseline`) for `node_id` inside `tree`,
    /// always evaluated in the snapshot's own `self.metric` for apples-to-apples accuracy.
    pub fn delta_for(&self, tree: &DiskTree, node_id: u32) -> i64 {
        if (node_id as usize) >= tree.nodes.len() {
            return 0;
        }
        let cur_sz = tree.nodes[node_id as usize].metric_size(self.metric);
        let h = hash_node_path(tree, node_id);
        let old_sz = self.path_sizes.get(&h).copied().unwrap_or(0);
        (cur_sz as i128 - old_sz as i128).clamp(i64::MIN as i128, i64::MAX as i128) as i64
    }
}

#[inline]
fn hash_segment(parent_hash: u64, name: &str) -> u64 {
    let mut hasher = FxHasher::default();
    parent_hash.hash(&mut hasher);
    for b in name.bytes() {
        b.to_ascii_lowercase().hash(&mut hasher);
    }
    0xFFu8.hash(&mut hasher);
    hasher.finish()
}

fn hash_node_path(tree: &DiskTree, node_id: u32) -> u64 {
    let chain = tree.breadcrumb_chain(node_id);
    let mut h = hash_segment(0, "");
    for &nid in chain.iter().skip(1) {
        h = hash_segment(h, tree.node_name(nid));
    }
    h
}

#[inline]
fn detect_is_volume_root(path: &str) -> bool {
    let trimmed = path.trim().trim_end_matches('\\');
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        return true;
    }
    if let Some(unc) = trimmed.strip_prefix(r"\\") {
        let mut segs = unc.split('\\').filter(|s| !s.is_empty());
        let host = segs.next();
        let share = segs.next();
        let extra = segs.next();
        if host.is_some() && extra.is_none() {
            if let Some(sh) = share {
                // Only administrative drive shares (`C$`, `D$`, ...) represent a full volume root
                return sh.len() == 2
                    && sh.as_bytes()[0].is_ascii_alphabetic()
                    && sh.as_bytes()[1] == b'$';
            }
        }
    }
    false
}

#[inline]
fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    &s[..idx]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arena_aggregation_sorting_and_search() {
        let mut tree = DiskTree::new(r"C:\".to_owned(), 16);
        let d_videos = tree.add_child(0, "Videos", 0, 0, FLAG_IS_DIR);
        let d_docs = tree.add_child(0, "Документы", 0, 0, FLAG_IS_DIR);

        let f_big = tree.add_child(d_videos, "movie.mp4", 5_000_000_000, 5_000_003_584, 0);
        let _f_small = tree.add_child(d_videos, "clip.mkv", 200_000_000, 200_003_584, 0);
        let f_pdf = tree.add_child(d_docs, "отчёт.pdf", 12_000_000, 12_001_280, 0);
        let f_iso = tree.add_child(0, "win11.iso", 6_200_000_000, 6_200_000_000, 0);

        tree.finalize(SizeMetric::Logical);

        // Root aggregates all sizes & counts
        assert_eq!(tree.nodes[0].size, 11_412_000_000);
        assert_eq!(tree.nodes[0].file_count, 4);
        assert_eq!(tree.nodes[0].dir_count, 2);

        // Children of root sorted descending: win11.iso (6.2G) > Videos (5.2G) > Документы (12M)
        let root_children: Vec<u32> = tree.children(0).collect();
        assert_eq!(root_children, vec![f_iso, d_videos, d_docs]);

        // Full path reconstruction including Cyrillic
        assert_eq!(tree.full_path(f_pdf), r"C:\Документы\отчёт.pdf");
        assert_eq!(tree.breadcrumb_chain(f_pdf), vec![0, d_docs, f_pdf]);

        // Extension & category analytics
        assert_eq!(tree.nodes[f_big as usize].category(), FileCategory::Video);
        assert_eq!(tree.nodes[f_iso as usize].category(), FileCategory::DiskImage);
        assert_eq!(tree.largest_files[0], f_iso);
        assert_eq!(tree.largest_files[1], f_big);

        // Subtree search by glob & Cyrillic substring
        assert_eq!(tree.search_in_subtree(0, "*.iso", SizeMetric::Logical, 10), vec![f_iso]);
        assert_eq!(tree.search_in_subtree(0, "отчёт", SizeMetric::Logical, 10), vec![f_pdf]);

        // CSV export contains header + 3 root entries
        let csv = tree.export_csv(0, SizeMetric::Logical);
        assert_eq!(csv.lines().count(), 4);

        // Name-chain preservation across live->final tree handoff
        let sub = tree.add_child(d_videos, "Series", 0, 0, FLAG_IS_DIR);
        let chain = tree.name_chain(sub);
        assert_eq!(chain, vec!["Videos".to_owned(), "Series".to_owned()]);
        assert_eq!(tree.find_node_by_chain(&chain), sub);
        assert_eq!(
            tree.find_node_by_chain(&["videos".to_owned(), "nonexistent".to_owned()]),
            d_videos
        );
    }

    #[test]
    fn live_snapshot_handles_winsxs_flood_and_deep_drilldown() {
        let mut tree = DiskTree::new(r"C:\".to_owned(), 30_000);
        let d_win = tree.add_child(0, "Windows", 0, 0, FLAG_IS_DIR);
        let d_winsxs = tree.add_child(d_win, "WinSxS", 0, 0, FLAG_IS_DIR);
        // Simulate 25,000 WinSxS subdirectories flooding the arena first
        for i in 0..25_000u32 {
            let sub = tree.add_child(d_winsxs, &format!("amd64_pkg_{i}"), 0, 0, FLAG_IS_DIR);
            let _ = tree.add_child(sub, "tiny.dll", 1024, 4096, 0);
        }

        // Now add a deeply nested (depth 7!) branch under Users AFTER the 25K WinSxS flood
        let d_users = tree.add_child(0, "Users", 0, 0, FLAG_IS_DIR);
        let mut cur = d_users;
        for name in ["Alex", "AppData", "Local", "Google", "Chrome", "UserData"] {
            cur = tree.add_child(cur, name, 0, 0, FLAG_IS_DIR);
        }
        let _big_cache = tree.add_child(cur, "cache_data.bin", 5_000_000_000, 5_000_000_000, 0);

        // Simulate live ancestor aggregation (finalize populates exact sizes for test verification)
        tree.finalize(SizeMetric::Logical);

        // 1. Root snapshot must include Users with its real nested children despite 25K WinSxS dirs
        let empty_exp = HashSet::new();
        let root_snap = tree.build_live_snapshot(0, &empty_exp, SizeMetric::Logical, 0.5, "Win32");
        assert!(root_snap.tree.nodes.len() < 4000);
        let users_snap = root_snap
            .tree
            .children(0)
            .find(|&id| root_snap.tree.node_name(id) == "Users")
            .expect("Users visible in live root snapshot");
        assert!(root_snap.tree.children(users_snap).count() >= 1);

        // 2. Deep drill-down to depth 7 (`UserData`) must IMMEDIATELY expose `cache_data.bin`!
        let deep_snap = tree.build_live_snapshot(cur, &empty_exp, SizeMetric::Logical, 0.6, "Win32");
        assert_eq!(deep_snap.tree.node_name(deep_snap.focus_snap_id), "UserData");
        let found_file = deep_snap
            .tree
            .children(deep_snap.focus_snap_id)
            .any(|id| deep_snap.tree.node_name(id) == "cache_data.bin");
        assert!(found_file, "deep file must be immediately visible during live drill-down");
        assert_eq!(deep_snap.snap_to_source[deep_snap.focus_snap_id as usize], cur);

        // 3. Verify volume root detection distinguishes C$ from regular folder shares
        assert!(detect_is_volume_root(r"C:\"));
        assert!(detect_is_volume_root(r"\\PC-01\C$"));
        assert!(!detect_is_volume_root(r"\\PC-01\C$\Users"));
        assert!(!detect_is_volume_root(r"\\FILESRV\SharedDocs"));
    }

    #[test]
    fn delete_subtree_recomputes_all_analytics_and_totals_accurately() {
        let mut tree = DiskTree::new(r"\\PC-01\C$".to_owned(), 64);
        let d_users = tree.add_child(0, "Users", 0, 0, FLAG_IS_DIR);
        let d_old = tree.add_child(d_users, "OldBackups", 0, 0, FLAG_IS_DIR);
        let f_iso = tree.add_child(d_old, "win11.iso", 5_000_000_000, 5_000_000_000, 0);
        let _f_zip = tree.add_child(d_old, "archive.zip", 1_000_000_000, 1_000_000_000, 0);
        let f_keep = tree.add_child(d_users, "notes.pdf", 200_000_000, 200_000_000, 0);
        tree.finalize(SizeMetric::Logical);

        assert_eq!(tree.nodes[0].size, 6_200_000_000);
        assert_eq!(tree.largest_files[0], f_iso);
        assert_eq!(tree.category_stats[FileCategory::DiskImage as usize].size, 5_000_000_000);

        // Delete entire OldBackups folder -> ALL analytics & totals must update to 0-error exact values!
        tree.mark_subtree_deleted(d_old);
        assert_eq!(tree.nodes[0].size, 200_000_000);
        assert_eq!(tree.nodes[d_users as usize].size, 200_000_000);
        assert_eq!(tree.nodes[0].file_count, 1);
        assert_eq!(tree.nodes[0].dir_count, 1);
        assert_eq!(tree.category_stats[FileCategory::DiskImage as usize].size, 0);
        assert_eq!(tree.category_stats[FileCategory::Archive as usize].size, 0);
        assert_eq!(tree.category_stats[FileCategory::Document as usize].size, 200_000_000);
        assert_eq!(tree.largest_files.first().copied(), Some(f_keep));
        assert!(tree.ext_stats.iter().all(|e| e.ext != ".iso" && e.ext != ".zip"));
        assert!(tree.children(d_users).all(|cid| cid != d_old));
        assert!(tree.search_in_subtree(0, "*.iso", SizeMetric::Logical, 10).is_empty());
    }

    #[test]
    fn perf_and_math_audit_200k_nodes_pipeline() {
        use std::time::Instant;
        use eframe::egui::{Pos2, Rect};
        use crate::model::export_html_report;
        use crate::viz::TreemapCache;

        let t0 = Instant::now();
        let mut tree = DiskTree::new(r"C:\".to_owned(), 210_000);
        tree.engine_name = "PerfAudit".to_owned();
        tree.volume_total_bytes = Some(512_000_000_000);
        tree.volume_free_bytes = Some(180_000_000_000);

        let d_win = tree.add_child(0, "Windows", 0, 0, FLAG_IS_DIR);
        let d_sxs = tree.add_child(d_win, "WinSxS", 0, 0, FLAG_IS_DIR);
        let d_users = tree.add_child(0, "Users", 0, 0, FLAG_IS_DIR);
        let d_ivan = tree.add_child(d_users, "Ivan", 0, 0, FLAG_IS_DIR);
        let d_dl = tree.add_child(d_ivan, "Downloads", 0, 0, FLAG_IS_DIR);
        let d_vms = tree.add_child(d_ivan, "VirtualMachines", 0, 0, FLAG_IS_DIR);

        let mut expected_bytes: u64 = 0;
        // 5 huge VMs/ISOs
        for i in 0..5u64 {
            let sz = 12_000_000_000 + i * 2_000_000_000;
            tree.add_child(d_vms, &format!("server_vm_{i}.vhdx"), sz, sz, 0);
            expected_bytes += sz;
        }
        // 1,000 medium downloads
        for i in 0..1_000u64 {
            let sz = 15_000_000 + (i % 50) * 500_000;
            tree.add_child(d_dl, &format!("installer_{i:04}.zip"), sz, sz, 0);
            expected_bytes += sz;
        }
        // 200,000 tiny micro-files across 500 WinSxS subdirs (stress test!)
        for dir_i in 0..500u32 {
            let sub = tree.add_child(d_sxs, &format!("amd64_pkg_{dir_i:04}"), 0, 0, FLAG_IS_DIR);
            for f_i in 0..400u32 {
                let sz = 16_384 + ((dir_i as u64 + f_i as u64) % 8) * 4096;
                tree.add_child(sub, &format!("mod_{f_i:03}.dll"), sz, sz, 0);
                expected_bytes += sz;
            }
        }
        let build_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t_fin = Instant::now();
        tree.finalize(SizeMetric::Logical);
        let fin_ms = t_fin.elapsed().as_secs_f64() * 1000.0;

        // Exact math verification across 201,005 files!
        assert_eq!(tree.nodes[0].size, expected_bytes, "exact root byte sum");
        assert_eq!(tree.nodes[0].file_count, 201_005);
        let cat_sum: u64 = tree.category_stats.iter().map(|c| c.size).sum();
        assert_eq!(cat_sum, expected_bytes, "category_stats must sum to exact root bytes");
        let ext_sum: u64 = tree.ext_stats.iter().map(|e| e.size).sum();
        assert_eq!(ext_sum, expected_bytes, "ext_stats must sum to exact root bytes");

        // Live snapshot timing & deep drilldown check
        let t_snap = Instant::now();
        let empty = HashSet::new();
        let snap = tree.build_live_snapshot(d_dl, &empty, SizeMetric::Logical, 0.5, "Win32");
        let snap_ms = t_snap.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(snap.tree.node_name(snap.focus_snap_id), "Downloads");

        // Treemap cold layout at 3440x1440 (21:9 ultrawide!)
        let t_tm = Instant::now();
        let mut cache = TreemapCache::default();
        let canvas = Rect::from_min_size(Pos2::ZERO, eframe::egui::Vec2::new(3100.0, 1320.0));
        cache.ensure_layout(&tree, 0, canvas, SizeMetric::Logical, 2, true, 1, None);
        let tm_ms = t_tm.elapsed().as_secs_f64() * 1000.0;
        assert!(cache.tiles.len() <= 300, "treemap noise collapsing kept tile count crisp: {}", cache.tiles.len());

        // Interactive HTML report generation speed & compactness
        let t_html = Instant::now();
        let html = export_html_report(&tree, 0, SizeMetric::Logical, true);
        let html_ms = t_html.elapsed().as_secs_f64() * 1000.0;
        assert!(html.len() < 400_000, "HTML report should stay compact (<400KB), got {}B", html.len());

        let bytes_per_node = tree.memory_usage_bytes() as f64 / tree.nodes.len() as f64;
        assert!(bytes_per_node < 85.0, "memory per node unexpectedly high: {bytes_per_node:.1} B");

        eprintln!(
            "[PERF 201K files] build={build_ms:.1}ms | finalize={fin_ms:.1}ms | live_snap={snap_ms:.2}ms | treemap_21_9={tm_ms:.2}ms ({} tiles, {} collapsed) | html={html_ms:.2}ms ({:.1} KB) | RAM={:.1} B/node ({:.1} MB)",
            cache.tiles.len(),
            cache.collapsed_groups.len(),
            html.len() as f64 / 1024.0,
            bytes_per_node,
            tree.memory_usage_bytes() as f64 / (1024.0 * 1024.0),
        );
    }

    #[test]
    fn smart_filters_file_age_scoped_top_and_ram_diff() {
        // 1. Node remains strictly 48 bytes even with `modified_days: u16`!
        assert_eq!(std::mem::size_of::<Node>(), 48);

        let today = crate::model::today_epoch_days().max(20_000);
        let mut tree = DiskTree::new(r"C:\".to_owned(), 32);
        let d_win = tree.add_child_with_mtime(0, "Windows", 0, 0, FLAG_IS_DIR, today - 400);
        let d_users = tree.add_child_with_mtime(0, "Users", 0, 0, FLAG_IS_DIR, today - 100);
        let d_dl = tree.add_child_with_mtime(d_users, "Downloads", 0, 0, FLAG_IS_DIR, today - 50);

        let f_win_big = tree.add_child_with_mtime(
            d_win,
            "installer.iso",
            800 * 1024 * 1024,
            800 * 1024 * 1024,
            0,
            today - 2,
        );
        let f_fresh_big = tree.add_child_with_mtime(
            d_dl,
            "ubuntu.iso",
            1_500 * 1024 * 1024,
            1_500 * 1024 * 1024,
            0,
            today - 3,
        );
        let f_old_big = tree.add_child_with_mtime(
            d_dl,
            "archive_2022.zip",
            600 * 1024 * 1024,
            600 * 1024 * 1024,
            0,
            today - 500,
        );
        let f_tiny = tree.add_child_with_mtime(d_dl, "readme.txt", 4 * 1024, 4 * 1024, 0, today - 1);

        tree.finalize(SizeMetric::Logical);

        // 2. Modified date bubbles up to parent folders (`Downloads` -> `today - 1`, `Windows` -> `today - 2`)
        assert_eq!(tree.nodes[d_dl as usize].modified_days, today - 1);
        assert_eq!(tree.nodes[d_users as usize].modified_days, today - 1);
        assert_eq!(tree.nodes[d_win as usize].modified_days, today - 2);

        // 3. Combined smart power-filters (`>500MB age<7d -Windows`)
        let q1 = ParsedQuery::parse(">500MB age<7d -Windows");
        assert!(q1.matches_node(&tree, f_fresh_big, SizeMetric::Logical, today));
        assert!(!q1.matches_node(&tree, f_win_big, SizeMetric::Logical, today));
        assert!(!q1.matches_node(&tree, f_old_big, SizeMetric::Logical, today));
        assert!(!q1.matches_node(&tree, f_tiny, SizeMetric::Logical, today));

        let q_old = ParsedQuery::parse("age>1y *.zip");
        assert!(q_old.matches_node(&tree, f_old_big, SizeMetric::Logical, today));
        assert!(!q_old.matches_node(&tree, f_fresh_big, SizeMetric::Logical, today));

        let q_small = ParsedQuery::parse("<10KB");
        assert!(q_small.matches_node(&tree, f_tiny, SizeMetric::Logical, today));
        assert!(!q_small.matches_node(&tree, f_fresh_big, SizeMetric::Logical, today));

        let found = tree.search_in_subtree(0, ">500MB *.iso -Windows", SizeMetric::Logical, 10);
        assert_eq!(found, vec![f_fresh_big]);

        // 4. Scoped Top Files & Extensions (`Downloads` only excludes `Windows\installer.iso`)
        let (scoped_files, scoped_exts) =
            tree.scoped_top_files_and_exts(d_dl, SizeMetric::Logical, 10);
        assert_eq!(scoped_files, vec![f_fresh_big, f_old_big, f_tiny]);
        assert!(scoped_exts.iter().any(|e| e.ext == ".iso" && e.count == 1));
        assert!(scoped_exts.iter().any(|e| e.ext == ".zip" && e.count == 1));

        // 5. RAM-only Before/After DiffSnapshot (`Было / Стало`)
        let snap = DiffSnapshot::capture(&tree, SizeMetric::Logical);
        assert!(snap.matches_root(r"c:\"));
        assert!(!snap.matches_root(r"D:\"));
        assert_eq!(snap.delta_for(&tree, d_dl), 0);

        // Simulate freeing `archive_2022.zip` (-600 MB) and adding a new 200 MB log under Windows (+200 MB)
        tree.mark_subtree_deleted(f_old_big);
        assert_eq!(
            snap.delta_for(&tree, d_dl),
            -(600 * 1024 * 1024)
        );
        assert_eq!(
            snap.delta_for(&tree, 0),
            -(600 * 1024 * 1024)
        );

        let mut tree_after = DiskTree::new(r"C:\".to_owned(), 16);
        let d_win2 = tree_after.add_child_with_mtime(0, "Windows", 0, 0, FLAG_IS_DIR, today);
        let _ = tree_after.add_child_with_mtime(
            d_win2,
            "installer.iso",
            800 * 1024 * 1024,
            800 * 1024 * 1024,
            0,
            today - 2,
        );
        let _ = tree_after.add_child_with_mtime(
            d_win2,
            "crash.dmp",
            200 * 1024 * 1024,
            200 * 1024 * 1024,
            0,
            today,
        );
        tree_after.finalize(SizeMetric::Logical);
        assert_eq!(
            snap.delta_for(&tree_after, d_win2),
            200 * 1024 * 1024
        );
    }

    #[test]
    fn memory_leak_stress_repeated_scans_and_subtree_compaction() {
        use std::sync::atomic::AtomicBool;
        use crate::scanner::shell::current_process_memory_bytes;
        use crate::scanner::{win32_walk, ScanProgress, SmbProfile};

        // Part A: 15 consecutive `replace_subtree` cycles on a 6,000-file folder must trigger
        // automatic dead-node compaction so node count & arena RAM stay strictly flat (0 leak!)
        let mut tree = DiskTree::new(r"C:\".to_owned(), 8_192);
        let d_keep = tree.add_child(0, "Keep", 0, 0, FLAG_IS_DIR);
        let _ = tree.add_child(d_keep, "stay.iso", 1_000_000, 1_000_000, 0);
        let mut target_id = tree.add_child(0, "HotFolder", 0, 0, FLAG_IS_DIR);
        for i in 0..6_000u32 {
            tree.add_child(target_id, &format!("f_{i:04}.dat"), 4096, 4096, 0);
        }
        tree.finalize(SizeMetric::Logical);
        let baseline_nodes = tree.nodes.len();
        let baseline_mem = tree.memory_usage_bytes();

        let mut compactions = 0usize;
        for cycle in 0..15u32 {
            let mut sub = DiskTree::new(r"C:\HotFolder".to_owned(), 6_100);
            for i in 0..6_000u32 {
                sub.add_child_with_mtime(
                    0,
                    &format!("f_{cycle}_{i:04}.dat"),
                    4096,
                    4096,
                    0,
                    20_000 + cycle as u16,
                );
            }
            sub.finalize(SizeMetric::Logical);
            if let Some(remap) = tree.replace_subtree(target_id, &sub, SizeMetric::Logical) {
                compactions += 1;
                target_id = remap[target_id as usize];
            }
            assert_eq!(tree.nodes[0].file_count, 6_001);
            assert_eq!(tree.nodes[0].size, 1_000_000 + 6_000 * 4096);
        }
        assert!(compactions >= 5, "expected automatic arena compaction, got {compactions}");
        assert!(
            tree.nodes.len() <= baseline_nodes * 2,
            "dead nodes leaked without compaction: {} vs baseline {}",
            tree.nodes.len(),
            baseline_nodes
        );
        assert!(
            tree.memory_usage_bytes() <= baseline_mem * 2 + 256 * 1024,
            "arena RAM crept up: {} vs baseline {}",
            tree.memory_usage_bytes(),
            baseline_mem
        );

        // Part B: 20 consecutive real Win32 scans of `C:\Windows\System32` (26K files × 20 = 520K files)
        // must release memory cleanly with flat process WorkingSetSize!
        let sys32 = r"C:\Windows\System32";
        if std::path::Path::new(sys32).exists() {
            // Warm up 2 scans first so allocator arenas stabilize
            for _ in 0..2 {
                let p = ScanProgress::new();
                let c = AtomicBool::new(false);
                let t = win32_walk::scan_win32_parallel(
                    sys32,
                    false,
                    false,
                    SmbProfile::Balanced,
                    SizeMetric::Logical,
                    &p,
                    &c,
                )
                .expect("warmup scan");
                drop(t);
            }
            let ram_before = current_process_memory_bytes();

            for _ in 0..18 {
                let p = ScanProgress::new();
                let c = AtomicBool::new(false);
                let t = win32_walk::scan_win32_parallel(
                    sys32,
                    false,
                    false,
                    SmbProfile::Balanced,
                    SizeMetric::Logical,
                    &p,
                    &c,
                )
                .expect("repeated scan");
                let empty = HashSet::new();
                let snap = t.build_live_snapshot(0, &empty, SizeMetric::Logical, 0.1, "Win32");
                drop(snap);
                drop(t);
            }
            let ram_after = current_process_memory_bytes();
            let growth_mb = (ram_after as f64 - ram_before as f64) / (1024.0 * 1024.0);
            eprintln!(
                "[MEM LEAK STRESS 20x System32 + 15x subtree] compactions={compactions} | nodes={} (base={}) | WS before={:.1} MB -> after={:.1} MB (delta={:+.1} MB)",
                tree.nodes.len(),
                baseline_nodes,
                ram_before as f64 / (1024.0 * 1024.0),
                ram_after as f64 / (1024.0 * 1024.0),
                growth_mb,
            );
            assert!(
                growth_mb < 15.0,
                "possible memory leak across 18 full System32 scans: WorkingSet grew by {growth_mb:.1} MB!"
            );
        }
    }
}
