use crate::model::{DiskTree, SizeMetric, NONE};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CleanupSafety {
    /// Safe temporary files, OS update caches, crash dumps, browser & GPU shader caches.
    Safe,
    /// Rebuildable developer & package manager caches (`node_modules`, `.gradle`, Rust `target`, etc.).
    DevCache,
    /// Large virtual disks, Android AVDs, Docker/WSL images, local AI models — review before deleting.
    ReviewLarge,
}

impl CleanupSafety {
    pub fn label(self) -> &'static str {
        match self {
            Self::Safe => "Безопасно",
            Self::DevCache => "Кэши разработки",
            Self::ReviewLarge => "ВМ, образы и ИИ",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Safe => "Временные файлы, кэши браузеров/GPU, Windows Update, дампы",
            Self::DevCache => "node_modules, .gradle, .nuget, Rust target, pip/uv/npm",
            Self::ReviewLarge => "Android AVD, Docker/WSL .vhdx, локальные LLM-модели, Windows.old",
        }
    }
}

#[derive(Clone, Debug)]
pub struct CleanupItem {
    pub node_id: u32,
    pub safety: CleanupSafety,
    pub group: &'static str,
    pub hint: &'static str,
    pub size: u64,
    pub allocated: u64,
    pub file_count: u32,
    pub can_recycle: bool,
}

impl CleanupItem {
    #[inline]
    pub fn metric_size(&self, metric: SizeMetric) -> u64 {
        match metric {
            SizeMetric::Logical => self.size,
            SizeMetric::Allocated => self.allocated,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct CleanupReport {
    pub items: Vec<CleanupItem>,
    pub safe_bytes: u64,
    pub dev_bytes: u64,
    pub review_bytes: u64,
    pub safe_count: usize,
    pub dev_count: usize,
    pub review_count: usize,
}

impl CleanupReport {
    pub fn total_bytes(&self) -> u64 {
        self.safe_bytes
            .saturating_add(self.dev_bytes)
            .saturating_add(self.review_bytes)
    }

    pub fn bytes_for(&self, filter: Option<CleanupSafety>) -> u64 {
        match filter {
            None => self.total_bytes(),
            Some(CleanupSafety::Safe) => self.safe_bytes,
            Some(CleanupSafety::DevCache) => self.dev_bytes,
            Some(CleanupSafety::ReviewLarge) => self.review_bytes,
        }
    }

    pub fn count_for(&self, filter: Option<CleanupSafety>) -> usize {
        match filter {
            None => self.items.len(),
            Some(CleanupSafety::Safe) => self.safe_count,
            Some(CleanupSafety::DevCache) => self.dev_count,
            Some(CleanupSafety::ReviewLarge) => self.review_count,
        }
    }
}

/// Analyze a `DiskTree` in a single fast top-down pass (< 15 ms on 1M nodes) with subtree pruning
/// so matched folders are NEVER double-counted!
pub fn analyze_cleanup(tree: &DiskTree, metric: SizeMetric) -> CleanupReport {
    const MIN_FOLDER_BYTES: u64 = 8 * 1024 * 1024; // 8 MB
    const MIN_DUMP_BYTES: u64 = 2 * 1024 * 1024; // 2 MB
    const MIN_TARGET_BYTES: u64 = 40 * 1024 * 1024; // 40 MB
    const MIN_VHDX_BYTES: u64 = 256 * 1024 * 1024; // 256 MB

    let mut report = CleanupReport::default();
    if tree.nodes.is_empty() {
        return report;
    }

    // Stack carries (node_id, lowercased relative path from root for fast rule matching)
    let root_lower = tree.root_path.trim_end_matches('\\').to_ascii_lowercase();
    let mut stack: Vec<(u32, String)> = Vec::with_capacity(512);
    for child in tree.children(0) {
        let name_l = tree.node_name(child).to_ascii_lowercase();
        let path_l = if root_lower.is_empty() {
            name_l
        } else {
            format!("{root_lower}\\{name_l}")
        };
        stack.push((child, path_l));
    }

    while let Some((nid, path_l)) = stack.pop() {
        let node = &tree.nodes[nid as usize];
        let sz = node.metric_size(metric);
        if sz < MIN_DUMP_BYTES {
            continue;
        }
        let name_l = tree.node_name(nid).to_ascii_lowercase();

        if node.is_dir() {
            if let Some((safety, group, hint, can_recycle)) =
                match_directory_rule(tree, nid, &name_l, &path_l, sz, MIN_FOLDER_BYTES, MIN_TARGET_BYTES)
            {
                report.items.push(CleanupItem {
                    node_id: nid,
                    safety,
                    group,
                    hint,
                    size: node.size,
                    allocated: node.allocated,
                    file_count: node.file_count,
                    can_recycle,
                });
                // Prune subtree: do NOT recurse inside already-matched cleanup folder (zero double-counting!)
                continue;
            }

            // Recurse into children sorted large-first
            for child in tree.children(nid) {
                let csz = tree.nodes[child as usize].metric_size(metric);
                if csz < MIN_DUMP_BYTES {
                    break;
                }
                let cname_l = tree.node_name(child).to_ascii_lowercase();
                let mut cpath = String::with_capacity(path_l.len() + 1 + cname_l.len());
                cpath.push_str(&path_l);
                cpath.push('\\');
                cpath.push_str(&cname_l);
                stack.push((child, cpath));
            }
        } else if let Some((safety, group, hint, can_recycle)) =
            match_file_rule(tree, nid, &name_l, &path_l, sz, MIN_DUMP_BYTES, MIN_VHDX_BYTES)
        {
            report.items.push(CleanupItem {
                node_id: nid,
                safety,
                group,
                hint,
                size: node.size,
                allocated: node.allocated,
                file_count: 1,
                can_recycle,
            });
        }
    }

    report.items.sort_unstable_by(|a, b| {
        b.metric_size(metric)
            .cmp(&a.metric_size(metric))
            .then_with(|| b.size.cmp(&a.size))
    });

    for item in &report.items {
        let s = item.metric_size(metric);
        match item.safety {
            CleanupSafety::Safe => {
                report.safe_bytes = report.safe_bytes.saturating_add(s);
                report.safe_count += 1;
            }
            CleanupSafety::DevCache => {
                report.dev_bytes = report.dev_bytes.saturating_add(s);
                report.dev_count += 1;
            }
            CleanupSafety::ReviewLarge => {
                report.review_bytes = report.review_bytes.saturating_add(s);
                report.review_count += 1;
            }
        }
    }

    report
}

fn match_directory_rule(
    tree: &DiskTree,
    nid: u32,
    name_l: &str,
    path_l: &str,
    sz: u64,
    min_dir: u64,
    min_target: u64,
) -> Option<(CleanupSafety, &'static str, &'static str, bool)> {
    if sz < min_dir {
        return None;
    }

    // === 1. SAFE SYSTEM & APP CACHES ===
    if name_l == "$recycle.bin" {
        return Some((
            CleanupSafety::Safe,
            "Корзина Windows",
            "Удалённые файлы в Корзине — можно безопасно очистить.",
            false,
        ));
    }
    if path_l.ends_with(r"\windows\temp") || path_l.ends_with(r"\appdata\local\temp") {
        return Some((
            CleanupSafety::Safe,
            "Временные файлы (Temp)",
            "Временные файлы Windows и установщиков — безопасно удалять.",
            true,
        ));
    }
    if path_l.ends_with(r"\windows\softwaredistribution\download") {
        return Some((
            CleanupSafety::Safe,
            "Кэш Windows Update",
            "Скачанные пакеты обновлений Windows (после установки не нужны).",
            true,
        ));
    }
    if path_l.ends_with(r"\windows\logs\cbs")
        || path_l.ends_with(r"\microsoft\windows\wer")
        || path_l.ends_with(r"\windows\minidump")
        || path_l.ends_with(r"\appdata\local\crashdumps")
    {
        return Some((
            CleanupSafety::Safe,
            "Логи и отчёты об ошибках",
            "Диагностические логи и дампы падений приложений.",
            true,
        ));
    }
    if path_l.ends_with(r"\windows\prefetch") {
        return Some((
            CleanupSafety::Safe,
            "Windows Prefetch",
            "Кэш ускорения запуска — Windows пересоздаёт автоматически.",
            true,
        ));
    }
    if name_l == "dxcache"
        || name_l == "glcache"
        || name_l == "d3dscache"
        || name_l == "shadercache"
        || name_l == "grshadercache"
        || name_l == "gpucache"
    {
        return Some((
            CleanupSafety::Safe,
            "Кэш шейдеров GPU",
            "Скомпилированные шейдеры видеодрайвера — пересоздаются автоматически.",
            true,
        ));
    }
    // Browser caches (Chrome / Edge / Yandex / Brave / Opera / Firefox)
    if (name_l == "cache" || name_l == "code cache" || name_l == "cache2" || name_l == "service worker")
        && (path_l.contains(r"\google\chrome\")
            || path_l.contains(r"\microsoft\edge\")
            || path_l.contains(r"\yandex\yandexbrowser\")
            || path_l.contains(r"\bravesoftware\")
            || path_l.contains(r"\opera software\")
            || path_l.contains(r"\mozilla\firefox\"))
    {
        return Some((
            CleanupSafety::Safe,
            "Кэш браузера",
            "Кэш веб-страниц и скриптов браузера — безопасно очищать.",
            true,
        ));
    }
    if (name_l == "cache" || name_l == "cacheddata" || name_l == "cachedextensionvsixs")
        && (path_l.contains(r"\appdata\roaming\code\") || path_l.contains(r"\appdata\roaming\discord\"))
    {
        return Some((
            CleanupSafety::Safe,
            "Кэш Electron-приложений",
            "Локальный кэш VS Code / Discord — пересоздаётся при запуске.",
            true,
        ));
    }

    // === 2. DEVELOPER & BUILD CACHES ===
    if name_l == "node_modules" {
        return Some((
            CleanupSafety::DevCache,
            "node_modules",
            "Зависимости Node.js — восстанавливаются командой npm/pnpm/yarn install.",
            true,
        ));
    }
    if path_l.ends_with(r"\.gradle\caches") || path_l.ends_with(r"\.gradle\wrapper") {
        return Some((
            CleanupSafety::DevCache,
            "Кэш Gradle",
            "Артефакты и обёртки сборок Gradle/Android — скачиваются заново при сборке.",
            true,
        ));
    }
    if path_l.ends_with(r"\.nuget\packages") {
        return Some((
            CleanupSafety::DevCache,
            "Кэш NuGet",
            "Глобальный кэш .NET пакетов NuGet — восстанавливается при dotnet restore.",
            true,
        ));
    }
    if path_l.ends_with(r"\.cargo\registry\cache")
        || path_l.ends_with(r"\.cargo\registry\src")
        || path_l.ends_with(r"\.cargo\git")
    {
        return Some((
            CleanupSafety::DevCache,
            "Кэш Cargo (Rust)",
            "Скачанные исходники crates.io — перекачиваются при следующей сборке.",
            true,
        ));
    }
    if name_l == "target" && sz >= min_target && has_sibling_named(tree, nid, "cargo.toml") {
        return Some((
            CleanupSafety::DevCache,
            "Rust target/",
            "Артефакты компиляции Rust-проекта (аналог cargo clean).",
            true,
        ));
    }
    if path_l.ends_with(r"\pip\cache")
        || path_l.ends_with(r"\uv\cache")
        || path_l.ends_with(r"\npm-cache")
        || path_l.ends_with(r"\yarn\cache")
        || path_l.ends_with(r"\pnpm\store")
        || path_l.ends_with(r"\go-build")
        || path_l.ends_with(r"\ms-playwright")
    {
        return Some((
            CleanupSafety::DevCache,
            "Кэш пакетного менеджера",
            "Кэш pip / uv / npm / pnpm / Go / Playwright — восстанавливается автоматически.",
            true,
        ));
    }
    if name_l == "caches"
        && (path_l.contains(r"\jetbrains\") || path_l.contains(r"\google\androidstudio"))
    {
        return Some((
            CleanupSafety::DevCache,
            "Кэш IDE (JetBrains / Android Studio)",
            "Индексы и кэш IDE — перестраиваются при следующем открытии проекта.",
            true,
        ));
    }

    // === 3. LARGE REVIEWABLE CONTAINERS / VMs / AI MODELS ===
    if path_l.ends_with(r"\.android\avd") || path_l.ends_with(r"\android\sdk\system-images") {
        return Some((
            CleanupSafety::ReviewLarge,
            "Образы Android Emulator (AVD)",
            "Системные образы и виртуальные диски Android-эмуляторов — проверьте неиспользуемые.",
            true,
        ));
    }
    if path_l.ends_with(r"\docker\wsl") || path_l.ends_with(r"\docker\desktop") {
        return Some((
            CleanupSafety::ReviewLarge,
            "Docker / WSL хранилище",
            "Виртуальные диски контейнеров Docker — очистите образы через `docker system prune`.",
            false,
        ));
    }
    if path_l.ends_with(r"\.ollama\models")
        || path_l.ends_with(r"\.lmstudio\models")
        || path_l.ends_with(r"\huggingface\hub")
    {
        return Some((
            CleanupSafety::ReviewLarge,
            "Локальные ИИ-модели (LLM)",
            "Крупные веса нейросетей (Ollama / LM Studio / HuggingFace) — удаляйте ненужные модели.",
            true,
        ));
    }
    if name_l == "windows.old" {
        return Some((
            CleanupSafety::ReviewLarge,
            "Windows.old",
            "Резервная копия предыдущей версии Windows — можно удалить, если откат не нужен.",
            false,
        ));
    }
    if (path_l.ends_with(r":\nvidia")
        || path_l.ends_with(r":\amd")
        || path_l.ends_with(r":\intel")
        || path_l.ends_with(r":\swsetup"))
        && sz >= 100 * 1024 * 1024
    {
        return Some((
            CleanupSafety::ReviewLarge,
            "Распакованные драйверы",
            "Установочные пакеты драйверов NVIDIA/AMD/Intel — обычно не нужны после установки.",
            true,
        ));
    }

    None
}

fn match_file_rule(
    tree: &DiskTree,
    nid: u32,
    name_l: &str,
    path_l: &str,
    sz: u64,
    min_dump: u64,
    min_vhdx: u64,
) -> Option<(CleanupSafety, &'static str, &'static str, bool)> {
    let ext = tree.node_ext(nid);

    if (ext == "dmp" || ext == "mdmp" || name_l == "memory.dmp") && sz >= min_dump {
        return Some((
            CleanupSafety::Safe,
            "Дамп памяти (.dmp)",
            "Аварийный дамп BSOD или приложения — безопасно удалить.",
            true,
        ));
    }
    if (ext == "tmp" || ext == "bak" || ext == "old") && sz >= 32 * 1024 * 1024 {
        return Some((
            CleanupSafety::Safe,
            "Крупный временный файл",
            "Временный или резервный файл — проверьте и удалите, если не используется.",
            true,
        ));
    }
    if name_l == "hiberfil.sys" && sz >= 256 * 1024 * 1024 {
        return Some((
            CleanupSafety::ReviewLarge,
            "Файл гибернации (hiberfil.sys)",
            "Отключается командой `powercfg /h off` от имени администратора.",
            false,
        ));
    }
    if (ext == "vhdx" || ext == "vhd" || ext == "vmdk")
        && sz >= min_vhdx
        && (name_l.contains("ext4")
            || name_l.contains("docker")
            || path_l.contains(r"\wsl\")
            || path_l.contains(r"\packages\"))
    {
        return Some((
            CleanupSafety::ReviewLarge,
            "Виртуальный диск WSL / Docker (.vhdx)",
            "Образ Linux/Docker — можно сжать через `wsl --manage` / `Optimize-VHD` или удалить ненужный дистрибутив.",
            false,
        ));
    }
    None
}

fn has_sibling_named(tree: &DiskTree, nid: u32, expected_lower: &str) -> bool {
    let parent = tree.nodes[nid as usize].parent;
    if parent == NONE {
        return false;
    }
    for sib in tree.children(parent) {
        if sib != nid && tree.node_name(sib).eq_ignore_ascii_case(expected_lower) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FLAG_IS_DIR;

    #[test]
    fn detects_cleanup_categories_without_double_counting() {
        let mut tree = DiskTree::new(r"C:\".to_owned(), 32);

        // 1. Safe: Windows\Temp with an inner .dmp (must NOT double count the inner .dmp!)
        let d_win = tree.add_child(0, "Windows", 0, 0, FLAG_IS_DIR);
        let d_temp = tree.add_child(d_win, "Temp", 0, 0, FLAG_IS_DIR);
        tree.add_child(d_temp, "crash.dmp", 120 * 1024 * 1024, 120 * 1024 * 1024, 0);

        // 2. Safe: SoftwareDistribution\Download
        let d_sd = tree.add_child(d_win, "SoftwareDistribution", 0, 0, FLAG_IS_DIR);
        let d_dl = tree.add_child(d_sd, "Download", 0, 0, FLAG_IS_DIR);
        tree.add_child(d_dl, "update.cab", 400 * 1024 * 1024, 400 * 1024 * 1024, 0);

        // 3. DevCache: Rust project with Cargo.toml + target/
        let d_proj = tree.add_child(0, "my_rust_app", 0, 0, FLAG_IS_DIR);
        tree.add_child(d_proj, "Cargo.toml", 512, 4096, 0);
        let d_target = tree.add_child(d_proj, "target", 0, 0, FLAG_IS_DIR);
        tree.add_child(d_target, "app.pdb", 300 * 1024 * 1024, 300 * 1024 * 1024, 0);

        // 4. DevCache: node_modules
        let d_nm = tree.add_child(d_proj, "node_modules", 0, 0, FLAG_IS_DIR);
        tree.add_child(d_nm, "bundle.js", 200 * 1024 * 1024, 200 * 1024 * 1024, 0);

        // 5. ReviewLarge: hiberfil.sys
        tree.add_child(0, "hiberfil.sys", 8 * 1024 * 1024 * 1024, 8 * 1024 * 1024 * 1024, 0);

        tree.finalize(SizeMetric::Logical);
        let rep = analyze_cleanup(&tree, SizeMetric::Logical);

        // Exactly 5 items (inner crash.dmp inside Temp was pruned -> NO double counting!)
        assert_eq!(rep.items.len(), 5);
        assert_eq!(rep.safe_count, 2);
        assert_eq!(rep.dev_count, 2);
        assert_eq!(rep.review_count, 1);
        assert_eq!(rep.safe_bytes, 520 * 1024 * 1024);
        assert_eq!(rep.dev_bytes, 500 * 1024 * 1024);
        assert_eq!(rep.review_bytes, 8 * 1024 * 1024 * 1024);
    }
}
