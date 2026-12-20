use rustc_hash::FxHashMap;

/// Sentinel value representing no node index in compact `u32` handles.
pub const NONE: u32 = u32::MAX;

/// Synthetic virtual tile ID for free disk space (only used in layout visualization, never stored in `nodes`).
pub const VIRTUAL_FREE: u32 = u32::MAX - 1;

/// Synthetic virtual tile ID for unaccounted/inaccessible volume space (VSS, protected folders, NTFS overhead).
pub const VIRTUAL_UNACCOUNTED: u32 = u32::MAX - 2;

#[inline]
pub fn is_virtual_node(id: u32) -> bool {
    id == VIRTUAL_FREE || id == VIRTUAL_UNACCOUNTED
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
    pub _pad: u16,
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
    /// Name of engine that produced this tree.
    pub engine_name: String,
    /// Elapsed wall-clock scan duration in seconds.
    pub scan_duration_secs: f64,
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
            engine_name: String::new(),
            scan_duration_secs: 0.0,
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
            _pad: 0,
        });
        idx
    }

    /// Add a file or directory directly under `parent` and link into `parent.first_child`.
    #[inline]
    pub fn add_child(
        &mut self,
        parent: u32,
        name: &str,
        size: u64,
        allocated: u64,
        flags: u8,
    ) -> u32 {
        let is_dir = (flags & FLAG_IS_DIR) != 0;
        let (ext_id, category) = if is_dir {
            (0, FileCategory::Folder)
        } else {
            self.intern_ext(name)
        };
        let idx = self.push_raw_node(parent, name, size, allocated, flags, ext_id, category);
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

    /// Fast structural clone used ONLY for tiny (< 2,500 node) live preview snapshots (< 0.1 ms).
    pub fn clone_shallow(&self) -> Self {
        Self {
            root_path: self.root_path.clone(),
            nodes: self.nodes.clone(),
            names: self.names.clone(),
            extensions: self.extensions.clone(),
            ext_lookup: FxHashMap::default(),
            ext_stats: Vec::new(),
            category_stats: self.category_stats,
            largest_files: Vec::new(),
            volume_total_bytes: self.volume_total_bytes,
            volume_free_bytes: self.volume_free_bytes,
            is_volume_root: self.is_volume_root,
            access_denied_count: self.access_denied_count,
            engine_name: self.engine_name.clone(),
            scan_duration_secs: self.scan_duration_secs,
        }
    }

    /// Lightweight category stats calculation for live preview snapshots.
    pub fn compute_category_quick(&mut self) {
        let mut cat_stats = [CategoryStat::default(); FileCategory::COUNT];
        for node in &self.nodes {
            if node.is_dir() {
                continue;
            }
            let c = (node.category as usize).min(FileCategory::COUNT - 1);
            cat_stats[c].size = cat_stats[c].size.saturating_add(node.size);
            cat_stats[c].allocated = cat_stats[c].allocated.saturating_add(node.allocated);
            cat_stats[c].count += 1;
        }
        self.category_stats = cat_stats;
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
            }
        }

        // 3. Sort children of every directory by chosen metric descending
        self.sort_children_by(sort_metric);

        // 4. Compute extension statistics, category stats, and top-150 largest files
        self.compute_analytics();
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

    /// Fast case-insensitive substring or `*.ext` search within subtree `scope_root`.
    /// Returns up to `limit` matching nodes sorted by size descending.
    pub fn search_in_subtree(
        &self,
        scope_root: u32,
        query: &str,
        metric: SizeMetric,
        limit: usize,
    ) -> Vec<u32> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let is_ext_glob = q.starts_with("*.") && q.len() > 2;
        let ext_needle = if is_ext_glob { &q[2..] } else { "" };

        let mut matches = Vec::with_capacity(256);
        let mut stack = vec![scope_root];
        while let Some(cur) = stack.pop() {
            let mut child = self.nodes[cur as usize].first_child;
            while child != NONE {
                let node = &self.nodes[child as usize];
                let matched = if is_ext_glob {
                    !node.is_dir() && self.node_ext(child) == ext_needle
                } else {
                    self.node_name(child).to_lowercase().contains(&q)
                };
                if matched {
                    matches.push(child);
                }
                if node.is_dir() {
                    stack.push(child);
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

#[inline]
fn detect_is_volume_root(path: &str) -> bool {
    let trimmed = path.trim().trim_end_matches('\\');
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        return true;
    }
    if let Some(unc) = trimmed.strip_prefix(r"\\") {
        // `\\HOST\C$` has exactly 2 non-empty segments
        return unc.split('\\').filter(|s| !s.is_empty()).count() == 2;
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
}
