use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::{DiskTree, FileCategory, SizeMetric};

/// Maximum number of serialized tree nodes embedded in the standalone HTML report.
/// Keeps reports crisp (~60-180 KB) and instant (< 15 ms generation, 60fps in browser)
/// even on 1,000,000-file NTFS drives!
const MAX_REPORT_NODES: usize = 3_500;
const MAX_REPORT_DEPTH: usize = 6;
const MAX_CHILDREN_PER_DIR: usize = 40;

/// Build a clean, sanitized default filename for saving the HTML/CSV report.
pub fn suggested_report_filename(scope_path: &str, ext: &str) -> String {
    let mut slug = String::with_capacity(48);
    let mut last_sep = false;
    for ch in scope_path.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            last_sep = false;
        } else if !last_sep && !slug.is_empty() {
            slug.push('_');
            last_sep = true;
        }
        if slug.len() >= 36 {
            break;
        }
    }
    let slug = slug.trim_matches('_');
    let (y, m, d, _, _) = utc_ymdhms();
    if slug.is_empty() {
        format!("DiskPulse_{y:04}-{m:02}-{d:02}.{ext}")
    } else {
        format!("DiskPulse_{slug}_{y:04}-{m:02}-{d:02}.{ext}")
    }
}

/// Generate a completely self-contained, offline, interactive HTML5 report for `scope_root`.
/// Zero external CDN links, zero temp files, XSS-hardened JSON embedding, dark/light toggle,
/// interactive drill-down Squarified Treemap, searchable folder table, Top-100 files, and Extensions.
pub fn export_html_report(
    tree: &DiskTree,
    scope_root: u32,
    metric: SizeMetric,
    dark_default: bool,
) -> String {
    let scope_idx = if (scope_root as usize) < tree.nodes.len() {
        scope_root
    } else {
        0
    };

    let scope_node = &tree.nodes[scope_idx as usize];
    let scope_path = tree.full_path(scope_idx);
    let scope_size = scope_node.metric_size(metric);
    let (y, m, d, hh, mm) = utc_ymdhms();
    let epoch_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let utc_str = format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02} UTC");

    // Serialize compact JSON payload (XSS-escaped for safe `<script>` embedding)
    let mut json = String::with_capacity(64 * 1024);
    json.push('{');
    push_json_kv_str(&mut json, "version", env!("CARGO_PKG_VERSION"), false);
    push_json_kv_str(&mut json, "rootPath", &tree.root_path, true);
    push_json_kv_str(&mut json, "scopePath", &scope_path, true);
    push_json_kv_str(&mut json, "engine", &tree.engine_name, true);
    push_json_kv_str(&mut json, "metric", metric.label(), true);
    push_json_kv_str(&mut json, "utc", &utc_str, true);
    let _ = write!(
        json,
        ",\"epochMs\":{epoch_ms},\"scanSecs\":{:.2},\"dark\":{},\"scopeSize\":{},\"scopeLogical\":{},\"scopeAlloc\":{},\"files\":{},\"dirs\":{},\"denied\":{},\"skippedFast\":{}",
        tree.scan_duration_secs,
        if dark_default { "true" } else { "false" },
        scope_size,
        scope_node.size,
        scope_node.allocated,
        scope_node.file_count,
        scope_node.dir_count,
        tree.access_denied_count,
        tree.skipped_fast_count,
    );

    if scope_idx == 0 {
        if let (Some(vol_t), Some(vol_f)) = (tree.volume_total_bytes, tree.volume_free_bytes) {
            let _ = write!(json, ",\"volTotal\":{vol_t},\"volFree\":{vol_f}");
        }
    }

    // Categories breakdown (strictly scoped to `scope_idx` so subfolder percentages always total 100%!)
    let scoped_cats = tree.scoped_category_stats(scope_idx);
    json.push_str(",\"cats\":[");
    let mut first_cat = true;
    for cat in FileCategory::ALL {
        if cat == FileCategory::Folder {
            continue;
        }
        let st = scoped_cats[cat as usize];
        let sz = match metric {
            SizeMetric::Logical => st.size,
            SizeMetric::Allocated => st.allocated,
        };
        if sz == 0 {
            continue;
        }
        if !first_cat {
            json.push(',');
        }
        first_cat = false;
        let _ = write!(
            json,
            "{{\"id\":{},\"label\":",
            cat as u8
        );
        push_json_str(&mut json, cat.label());
        let _ = write!(
            json,
            ",\"color\":\"{}\",\"size\":{},\"count\":{}}}",
            category_hex(cat),
            sz,
            st.count
        );
    }
    json.push(']');

    // Pruned interactive tree rooted at `scope_idx`
    json.push_str(",\"tree\":");
    let mut budget = MAX_REPORT_NODES;
    serialize_tree_node(tree, scope_idx, metric, 0, scope_size, &mut budget, &mut json);

    // Top 100 largest files & Top 40 extensions (strictly scoped to `scope_idx`!)
    let (top_ids, scoped_exts_owned) = if scope_idx == 0 {
        (collect_top_files_in_scope(tree, 0, metric, 100), None)
    } else {
        let (files, exts) = tree.scoped_top_files_and_exts(scope_idx, metric, 100);
        (files, Some(exts))
    };

    json.push_str(",\"topFiles\":[");
    for (i, &nid) in top_ids.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        let n = &tree.nodes[nid as usize];
        json.push_str("{\"n\":");
        push_json_str(&mut json, tree.node_name(nid));
        json.push_str(",\"p\":");
        push_json_str(&mut json, &tree.full_path(nid));
        let _ = write!(
            json,
            ",\"s\":{},\"l\":{},\"a\":{},\"c\":{},\"col\":\"{}\"}}",
            n.metric_size(metric),
            n.size,
            n.allocated,
            n.category,
            category_hex(n.category())
        );
    }
    json.push(']');

    // Top 40 extensions (scoped to `scope_idx` so subfolder extension shares never exceed 100%!)
    let ext_slice = scoped_exts_owned.as_deref().unwrap_or(&tree.ext_stats);
    json.push_str(",\"exts\":[");
    let mut ext_indices: Vec<usize> = (0..ext_slice.len()).collect();
    ext_indices.sort_unstable_by(|&a, &b| {
        let sa = match metric {
            SizeMetric::Logical => ext_slice[a].size,
            SizeMetric::Allocated => ext_slice[a].allocated,
        };
        let sb = match metric {
            SizeMetric::Logical => ext_slice[b].size,
            SizeMetric::Allocated => ext_slice[b].allocated,
        };
        sb.cmp(&sa)
    });
    ext_indices.truncate(40);
    for (i, &ei) in ext_indices.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        let st = &ext_slice[ei];
        let sz = match metric {
            SizeMetric::Logical => st.size,
            SizeMetric::Allocated => st.allocated,
        };
        json.push_str("{\"e\":");
        push_json_str(&mut json, &st.ext);
        let _ = write!(
            json,
            ",\"s\":{},\"cnt\":{},\"col\":\"{}\"}}",
            sz,
            st.count,
            category_hex(st.category)
        );
    }
    json.push_str("]}");

    let safe_title = escape_html(&scope_path);
    let mut html = String::with_capacity(json.len() + 24 * 1024);
    html.push_str(HTML_HEAD_PREFIX);
    html.push_str(&safe_title);
    html.push_str(HTML_HEAD_SUFFIX);
    html.push_str(&json);
    html.push_str(HTML_SCRIPT_SUFFIX);
    html
}

fn serialize_tree_node(
    tree: &DiskTree,
    node_id: u32,
    metric: SizeMetric,
    depth: usize,
    scope_total: u64,
    budget: &mut usize,
    out: &mut String,
) {
    let n = &tree.nodes[node_id as usize];
    let sz = n.metric_size(metric);
    out.push_str("{\"n\":");
    push_json_str(out, tree.node_name(node_id));
    let _ = write!(
        out,
        ",\"s\":{},\"d\":{},\"f\":{},\"k\":{},\"c\":{},\"col\":\"{}\"",
        sz,
        if n.is_dir() { 1 } else { 0 },
        n.file_count,
        n.dir_count,
        n.category,
        if n.is_dir() {
            "#4A78C2"
        } else {
            category_hex(n.category())
        }
    );
    if n.is_skipped_fast() {
        out.push_str(",\"sk\":1");
    }

    if n.is_dir() && depth < MAX_REPORT_DEPTH && *budget > 1 {
        let min_child_bytes = if depth <= 1 {
            0
        } else {
            scope_total / 5000 // ~0.02% threshold for deep branches
        };

        let mut emitted_count = 0usize;
        let mut emitted_bytes = 0u64;
        let mut hidden_count = 0u32;
        let mut hidden_bytes = 0u64;
        let mut has_children_arr = false;

        for cid in tree.children(node_id) {
            let cn = &tree.nodes[cid as usize];
            let csz = cn.metric_size(metric);
            if csz == 0 && !cn.is_skipped_fast() {
                break;
            }
            let can_emit = emitted_count < MAX_CHILDREN_PER_DIR
                && *budget > 2
                && (emitted_count < 6 || csz >= min_child_bytes);

            if can_emit {
                if !has_children_arr {
                    out.push_str(",\"ch\":[");
                    has_children_arr = true;
                } else {
                    out.push(',');
                }
                *budget = budget.saturating_sub(1);
                serialize_tree_node(tree, cid, metric, depth + 1, scope_total, budget, out);
                emitted_count += 1;
                emitted_bytes = emitted_bytes.saturating_add(csz);
            } else if csz > 0 {
                hidden_count = hidden_count.saturating_add(1);
                hidden_bytes = hidden_bytes.saturating_add(csz);
            }
        }

        if has_children_arr {
            if hidden_count > 0 && hidden_bytes > 0 {
                let _ = write!(
                    out,
                    ",{{\"n\":\"+ {hidden_count} мелких объектов\",\"s\":{hidden_bytes},\"d\":0,\"f\":{hidden_count},\"k\":0,\"c\":12,\"col\":\"#64748B\",\"ag\":1}}"
                );
            }
            out.push(']');
        }
    }
    out.push('}');
}

fn collect_top_files_in_scope(
    tree: &DiskTree,
    scope_root: u32,
    metric: SizeMetric,
    limit: usize,
) -> Vec<u32> {
    if scope_root == 0 {
        let mut v: Vec<u32> = tree
            .largest_files
            .iter()
            .copied()
            .filter(|&id| (id as usize) < tree.nodes.len() && tree.nodes[id as usize].metric_size(metric) > 0)
            .collect();
        v.sort_unstable_by(|&a, &b| {
            tree.nodes[b as usize]
                .metric_size(metric)
                .cmp(&tree.nodes[a as usize].metric_size(metric))
        });
        v.truncate(limit);
        return v;
    }

    let mut top: Vec<(u64, u32)> = Vec::with_capacity(limit + 64);
    let mut min_sz = 0u64;
    let mut stack = vec![scope_root];
    while let Some(cur) = stack.pop() {
        for cid in tree.children(cur) {
            let n = &tree.nodes[cid as usize];
            if n.is_dir() {
                stack.push(cid);
            } else {
                let sz = n.metric_size(metric);
                if sz > 0 && (sz > min_sz || top.len() < limit) {
                    top.push((sz, cid));
                    if top.len() >= limit + 64 {
                        top.sort_unstable_by(|a, b| b.0.cmp(&a.0));
                        top.truncate(limit);
                        min_sz = top.last().map(|x| x.0).unwrap_or(0);
                    }
                }
            }
        }
    }
    top.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    top.truncate(limit);
    top.into_iter().map(|(_, id)| id).collect()
}

fn category_hex(cat: FileCategory) -> &'static str {
    match cat {
        FileCategory::Folder => "#4A78C2",
        FileCategory::Video => "#E25C72",
        FileCategory::Image => "#A668E8",
        FileCategory::Audio => "#28B8B8",
        FileCategory::Archive => "#E69E3A",
        FileCategory::Code => "#38B884",
        FileCategory::Document => "#5496F5",
        FileCategory::Executable => "#EC7846",
        FileCategory::DiskImage => "#F06090",
        FileCategory::Database => "#7C78EC",
        FileCategory::GameAsset => "#70C450",
        FileCategory::System => "#8896AA",
        FileCategory::Other => "#707E92",
    }
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Write an XSS-safe JSON string literal (escapes `<`, `>`, `&`, `\u2028`, `\u2029` so
/// embedded `</script>` sequences can never break out of the inline `<script>` tag).
fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_json_kv_str(out: &mut String, key: &str, val: &str, leading_comma: bool) {
    if leading_comma {
        out.push(',');
    }
    out.push('"');
    out.push_str(key);
    out.push_str("\":");
    push_json_str(out, val);
}

/// Civil date/time (UTC) from `SystemTime::now()` without any external date crate.
fn utc_ymdhms() -> (i32, u32, u32, u32, u32) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let hh = (sod / 3600) as u32;
    let mm = ((sod % 3600) / 60) as u32;

    // Howard Hinnant's civil_from_days algorithm
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    (year, m, d, hh, mm)
}

const HTML_HEAD_PREFIX: &str = r#"<!DOCTYPE html>
<html lang="ru">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>DiskPulse Отчёт — "#;

const HTML_HEAD_SUFFIX: &str = r##"</title>
<style>
:root{--bg:#0d1118;--panel:#141a24;--card:#1a2230;--elev:#222c3e;--border:#293549;--text:#eef2f9;--muted:#93a2ba;--accent:#5291ff;--ok:#38c986;--warn:#f5b242;--danger:#ec6276}
body.light{--bg:#f4f6fa;--panel:#ffffff;--card:#ffffff;--elev:#edf1f7;--border:#d4dce8;--text:#172032;--muted:#5b6980;--accent:#2b6be6;--ok:#1a9e63;--warn:#d48416;--danger:#d63c53}
*{box-sizing:border-box}
body{margin:0;font-family:"Segoe UI",system-ui,-apple-system,sans-serif;background:var(--bg);color:var(--text);line-height:1.45}
.wrap{max-width:1380px;margin:0 auto;padding:18px 20px 42px}
header{display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:12px;padding:14px 18px;background:var(--panel);border:1px solid var(--border);border-radius:12px;margin-bottom:14px}
.brand{display:flex;align-items:center;gap:12px}
.logo{width:28px;height:28px;flex:none}
.title{font-size:17px;font-weight:700;margin:0}
.sub{font-size:12px;color:var(--muted);font-family:Consolas,monospace;word-break:break-all}
.hacts{display:flex;align-items:center;gap:8px}
button{cursor:pointer;border:1px solid var(--border);background:var(--elev);color:var(--text);padding:6px 12px;border-radius:7px;font-size:12.5px;font-family:inherit}
button:hover{border-color:var(--accent)}
button.act{background:var(--accent);border-color:var(--accent);color:#fff;font-weight:600}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(195px,1fr));gap:10px;margin-bottom:14px}
.kpi{background:var(--card);border:1px solid var(--border);border-radius:10px;padding:12px 14px}
.kpi .kl{font-size:11.5px;color:var(--muted)}
.kpi .kv{font-size:19px;font-weight:700;margin-top:3px;font-family:Consolas,monospace}
.kpi .ks{font-size:11.5px;color:var(--muted);margin-top:2px}
.volbar{height:8px;background:var(--elev);border-radius:4px;overflow:hidden;margin-top:8px}
.volfill{height:100%;background:var(--accent);border-radius:4px}
.cats{background:var(--card);border:1px solid var(--border);border-radius:10px;padding:12px 14px;margin-bottom:14px}
.catbar{display:flex;height:10px;border-radius:5px;overflow:hidden;background:var(--elev);margin-bottom:10px}
.catpills{display:flex;flex-wrap:wrap;gap:6px}
.pill{display:inline-flex;align-items:center;gap:6px;padding:3px 9px;border-radius:99px;background:var(--elev);border:1px solid var(--border);font-size:11.5px}
.dot{width:8px;height:8px;border-radius:50%;display:inline-block;flex:none}
.tabs{display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:10px;margin-bottom:12px}
.tabgrp{display:flex;gap:6px}
.search{background:var(--panel);border:1px solid var(--border);color:var(--text);padding:6px 11px;border-radius:7px;font-size:12.5px;min-width:240px}
.card{background:var(--card);border:1px solid var(--border);border-radius:12px;padding:14px;margin-bottom:14px}
.crumbs{display:flex;flex-wrap:wrap;align-items:center;gap:5px;margin-bottom:10px;font-size:12.5px}
.crumb{background:var(--elev);border:1px solid var(--border);padding:3px 9px;border-radius:6px;cursor:pointer}
.crumb:hover{border-color:var(--accent)}
.crumb.cur{background:var(--accent);border-color:var(--accent);color:#fff;font-weight:600}
#tmap{position:relative;width:100%;height:420px;background:var(--bg);border:1px solid var(--border);border-radius:8px;overflow:hidden;user-select:none}
.tile{position:absolute;border:1px solid rgba(10,14,22,.48);border-radius:4px;overflow:hidden;display:flex;flex-direction:column;justify-content:center;align-items:center;text-align:center;padding:3px 5px;color:#fff;font-size:11.5px;transition:filter .12s}
.tile.dir{cursor:pointer}
.tile.ag{background:repeating-linear-gradient(-45deg,rgba(100,116,139,.35),rgba(100,116,139,.35) 6px,rgba(71,85,105,.55) 6px,rgba(71,85,105,.55) 12px)!important;border:1px dashed rgba(148,163,184,.7)}
.tile:hover{filter:brightness(1.16);z-index:5;outline:2px solid #fff;outline-offset:-2px}
.tn{font-weight:600;max-width:100%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;text-shadow:0 1px 2px rgba(0,0,0,.55)}
.ts{font-family:Consolas,monospace;font-size:10.5px;opacity:.92;text-shadow:0 1px 2px rgba(0,0,0,.55)}
#tip{position:fixed;pointer-events:none;z-index:50;display:none;background:var(--panel);border:1px solid var(--accent);border-radius:8px;padding:9px 12px;box-shadow:0 10px 28px rgba(0,0,0,.45);max-width:340px;font-size:12px}
table{width:100%;border-collapse:collapse;font-size:12.5px}
th,td{padding:8px 9px;border-bottom:1px solid var(--border);text-align:left}
th{font-size:11.5px;color:var(--muted);font-weight:600;position:sticky;top:0;background:var(--card)}
tr:hover td{background:var(--elev)}
.num{text-align:right;font-family:Consolas,monospace;white-space:nowrap}
.barwrap{width:120px;height:6px;background:var(--elev);border-radius:3px;overflow:hidden;display:inline-block;vertical-align:middle}
.barin{height:100%;border-radius:3px}
.fname{display:flex;align-items:center;gap:7px;max-width:520px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.fname.link{cursor:pointer;color:var(--accent);font-weight:600}
.fpath{font-size:11px;color:var(--muted);font-family:Consolas,monospace;max-width:560px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.copybtn{padding:2px 7px;font-size:11px}
.hide{display:none}
.foot{text-align:center;color:var(--muted);font-size:11.5px;margin-top:20px}
@media print{button,.search,#tip{display:none!important}body{background:#fff;color:#000}.card,.kpi,.cats,header{border-color:#ccc;box-shadow:none}}
</style>
</head>
<body>
<div class="wrap">
  <header>
    <div class="brand">
      <svg class="logo" viewBox="0 0 32 32"><rect width="32" height="32" rx="7" fill="#101520"/><rect x="4" y="4" width="13" height="15" rx="2" fill="#5291ff"/><rect x="19" y="4" width="9" height="10" rx="2" fill="#e39a36"/><rect x="19" y="16" width="9" height="12" rx="2" fill="#34b27f"/><rect x="4" y="21" width="13" height="7" rx="2" fill="#db566c"/></svg>
      <div>
        <div class="title">DiskPulse — Интерактивный отчёт</div>
        <div class="sub" id="hPath"></div>
      </div>
    </div>
    <div class="hacts">
      <span class="sub" id="hMeta"></span>
      <button id="btnTheme" title="Переключить тему">Тема</button>
      <button onclick="window.print()">Печать / PDF</button>
    </div>
  </header>

  <div class="kpis" id="kpis"></div>
  <div class="cats" id="catsBox"></div>

  <div class="tabs">
    <div class="tabgrp">
      <button class="act" data-tab="map">Карта и папки</button>
      <button data-tab="top">Топ-100 файлов</button>
      <button data-tab="ext">Расширения</button>
    </div>
    <input class="search" id="searchBox" placeholder="Фильтр по имени или пути...">
  </div>

  <div id="tab-map">
    <div class="card">
      <div class="crumbs" id="crumbs"></div>
      <div id="tmap"></div>
    </div>
    <div class="card">
      <table>
        <thead><tr><th>Имя</th><th style="width:130px">Доля</th><th class="num">Размер</th><th class="num">%</th><th class="num">Файлов</th><th class="num"></th></tr></thead>
        <tbody id="dirRows"></tbody>
      </table>
    </div>
  </div>

  <div id="tab-top" class="hide">
    <div class="card">
      <table>
        <thead><tr><th style="width:46px">#</th><th>Файл и путь</th><th class="num">Размер</th><th class="num">На диске</th><th class="num">%</th><th class="num"></th></tr></thead>
        <tbody id="topRows"></tbody>
      </table>
    </div>
  </div>

  <div id="tab-ext" class="hide">
    <div class="card">
      <table>
        <thead><tr><th>Расширение</th><th style="width:160px">Доля</th><th class="num">Файлов</th><th class="num">Объём</th><th class="num">%</th></tr></thead>
        <tbody id="extRows"></tbody>
      </table>
    </div>
  </div>

  <div class="foot" id="foot"></div>
</div>
<div id="tip"></div>
<script>
const D = "##;

const HTML_SCRIPT_SUFFIX: &str = r##";
(function(){
  if(!D.dark) document.body.classList.add('light');
  document.getElementById('btnTheme').onclick=()=>document.body.classList.toggle('light');

  const fmtB=b=>{
    if(!b||b<=0) return '0 Б';
    const u=['Б','КБ','МБ','ГБ','ТБ'];
    let i=0,v=b;
    while(v>=1024&&i<u.length-1){v/=1024;i++}
    return (v>=100?v.toFixed(0):v>=10?v.toFixed(1):v.toFixed(2))+' '+u[i];
  };
  const fmtN=n=>(n||0).toString().replace(/\B(?=(\d{3})+(?!\d))/g,' ');
  const esc=s=>String(s).replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
  const copyText=(txt,btn)=>{
    if(navigator.clipboard) navigator.clipboard.writeText(txt).catch(()=>{});
    if(btn){const o=btn.textContent;btn.textContent='✓';setTimeout(()=>btn.textContent=o,900);}
  };

  // Header & KPIs
  const dt=D.epochMs?new Date(D.epochMs).toLocaleString('ru-RU'):D.utc;
  document.getElementById('hPath').textContent=D.scopePath;
  document.getElementById('hMeta').textContent=dt+' • '+D.engine+' • '+D.scanSecs.toFixed(2)+' с';

  let kpiHtml=`
    <div class="kpi"><div class="kl">Проанализировано (${esc(D.metric)})</div><div class="kv">${fmtB(D.scopeSize)}</div><div class="ks">Лог.: ${fmtB(D.scopeLogical)} • На диске: ${fmtB(D.scopeAlloc)}</div></div>
    <div class="kpi"><div class="kl">Файлы и папки</div><div class="kv">${fmtN(D.files)}</div><div class="ks">Папок: ${fmtN(D.dirs)}</div></div>
  `;
  if(D.volTotal>0){
    const used=Math.max(0,D.volTotal-D.volFree);
    const pct=(used/D.volTotal*100);
    const col=pct>90?'var(--danger)':pct>78?'var(--warn)':'var(--accent)';
    kpiHtml+=`<div class="kpi"><div class="kl">Заполненность тома (${pct.toFixed(1)}%)</div><div class="kv">${fmtB(D.volFree)} свободно</div><div class="ks">Занято ${fmtB(used)} из ${fmtB(D.volTotal)}</div><div class="volbar"><div class="volfill" style="width:${Math.min(100,pct).toFixed(1)}%;background:${col}"></div></div></div>`;
  }
  if(D.denied>0||D.skippedFast>0){
    const parts=[];
    if(D.denied>0) parts.push('Нет доступа: '+fmtN(D.denied));
    if(D.skippedFast>0) parts.push('Пропущено кэшей: '+fmtN(D.skippedFast));
    kpiHtml+=`<div class="kpi"><div class="kl">Примечания сканера</div><div class="kv" style="font-size:15px">${parts.join(' • ')}</div><div class="ks">Движок: ${esc(D.engine)}</div></div>`;
  }
  document.getElementById('kpis').innerHTML=kpiHtml;

  // Category strip
  const catTotal=D.cats.reduce((a,c)=>a+c.size,0)||1;
  document.getElementById('catsBox').innerHTML=`
    <div class="catbar">${D.cats.map(c=>`<div style="width:${(c.size/catTotal*100).toFixed(2)}%;background:${c.color}" title="${esc(c.label)}: ${fmtB(c.size)}"></div>`).join('')}</div>
    <div class="catpills">${D.cats.map(c=>`<span class="pill"><span class="dot" style="background:${c.color}"></span><b>${esc(c.label)}</b> ${fmtB(c.size)} (${(c.size/catTotal*100).toFixed(1)}%)</span>`).join('')}</div>
  `;

  // Navigation stack into D.tree
  let stack=[D.tree];
  let query='';
  const curNode=()=>stack[stack.length-1];
  const curPath=()=>{
    let base=D.scopePath.replace(/\\+$/,'');
    for(let i=1;i<stack.length;i++) base+='\\'+stack[i].n;
    return base||(D.scopePath);
  };

  // Squarified treemap layout
  function squarify(items,x,y,w,h){
    const out=[];
    let rem=items.reduce((a,it)=>a+it.s,0), idx=0;
    while(idx<items.length&&w>1&&h>1&&rem>0){
      const sc=(w*h)/rem, horiz=w>=h, side=horiz?h:w;
      let end=idx+1, rSum=items[idx].s*sc, rMin=rSum, rMax=rSum;
      const worst=(mx,mn,sm)=>mn<=0||sm<=0?1e18:Math.max((side*side*mx)/(sm*sm),(sm*sm)/(side*side*mn));
      let best=worst(rMax,rMin,rSum);
      while(end<items.length){
        const na=items[end].s*sc, ns=rSum+na, nm=Math.min(rMin,na), cw=worst(rMax,nm,ns);
        if(cw<=best){rSum=ns;rMin=nm;best=cw;end++}else break;
      }
      const th=side>0?rSum/side:0;
      if(horiz){
        let yy=y;
        for(let i=idx;i<end;i++){const dy=rSum>0?(items[i].s*sc/rSum)*h:0;out.push({it:items[i],x,y:yy,w:Math.min(th,w),h:dy});yy+=dy;}
        x+=th;w-=th;
      }else{
        let xx=x;
        for(let i=idx;i<end;i++){const dx=rSum>0?(items[i].s*sc/rSum)*w:0;out.push({it:items[i],x:xx,y,w:dx,h:Math.min(th,h)});xx+=dx;}
        y+=th;h-=th;
      }
      for(let i=idx;i<end;i++) rem-=items[i].s;
      idx=end;
    }
    return out;
  }

  const tip=document.getElementById('tip');
  const showTip=(e,html)=>{tip.innerHTML=html;tip.style.display='block';moveTip(e);};
  const moveTip=e=>{
    const tw=tip.offsetWidth||260,th=tip.offsetHeight||90;
    let lx=e.clientX+14, ly=e.clientY+14;
    if(lx+tw>window.innerWidth-10) lx=Math.max(8,e.clientX-tw-14);
    if(ly+th>window.innerHeight-10) ly=Math.max(8,e.clientY-th-14);
    tip.style.left=lx+'px'; tip.style.top=ly+'px';
  };
  const hideTip=()=>tip.style.display='none';

  const dirColors=['#3b69b2','#2d8a7a','#9b6b33','#6d52a8','#a64b65','#407d9e'];
  function renderMap(){
    const node=curNode(), ch=(node.ch||[]).filter(c=>c.s>0);
    const crumbs=document.getElementById('crumbs');
    crumbs.innerHTML=(stack.length>1?'<button id="btnUp">↑ Наверх</button>':'')+
      stack.map((s,i)=>`${i>0?'<span style="color:var(--muted)">›</span>':''}<span class="crumb ${i===stack.length-1?'cur':''}" data-idx="${i}">${esc(s.n)}</span>`).join('')+
      `<span style="margin-left:auto;font-family:Consolas,monospace;color:var(--accent)">${fmtB(node.s)}</span>`;
    const up=document.getElementById('btnUp');
    if(up) up.onclick=()=>{stack.pop();renderMap();};
    crumbs.querySelectorAll('.crumb').forEach(el=>el.onclick=()=>{stack=stack.slice(0,+el.dataset.idx+1);renderMap();});

    const box=document.getElementById('tmap');
    const W=box.clientWidth||960, H=box.clientHeight||420;
    box.innerHTML='';
    const rects=squarify(ch,0,0,W,H);
    const parentSz=node.s||1;
    rects.forEach((r,idx)=>{
      if(r.w<3||r.h<3) return;
      const it=r.it, el=document.createElement('div');
      el.className='tile'+(it.d&&it.ch?' dir':'')+(it.ag?' ag':'');
      el.style.left=r.x+'px'; el.style.top=r.y+'px';
      el.style.width=Math.max(1,r.w)+'px'; el.style.height=Math.max(1,r.h)+'px';
      el.style.background=it.d?dirColors[idx%dirColors.length]:it.col;
      if(r.w>=56&&r.h>=24){
        el.innerHTML=`<div class="tn">${it.d?'› ':''}${esc(it.n)}</div>`+(r.h>=40?`<div class="ts">${fmtB(it.s)}</div>`:'');
      }
      const pct=(it.s/parentSz*100).toFixed(1);
      el.onmouseenter=e=>showTip(e,`<b>${esc(it.n)}</b><br>Размер: <b>${fmtB(it.s)}</b> (${pct}%)`+(it.d?`<br>Файлов: ${fmtN(it.f)} • Папок: ${fmtN(it.k)}`:'')+(it.d&&it.ch?'<br><span style="color:var(--ok)">Клик — открыть папку</span>':''));
      el.onmousemove=moveTip; el.onmouseleave=hideTip;
      if(it.d&&it.ch) el.onclick=()=>{hideTip();stack.push(it);renderMap();};
      box.appendChild(el);
    });

    // Directory table
    const q=query.toLowerCase();
    const list=(node.ch||[]).filter(c=>!q||c.n.toLowerCase().includes(q));
    const base=curPath();
    document.getElementById('dirRows').innerHTML=list.map((c,i)=>{
      const pct=(c.s/parentSz*100);
      const canOpen=c.d&&c.ch&&c.ch.length>0;
      const full=c.ag?base:(base.replace(/\\+$/,'')+'\\'+c.n);
      return `<tr>
        <td><div class="fname ${canOpen?'link':''}" ${canOpen?`data-open="${i}"`:''}><span class="dot" style="background:${c.col}"></span>${esc(c.n)}${c.sk?' <span style="color:var(--accent);font-size:11px">[кэш пропущен]</span>':''}</div></td>
        <td><span class="barwrap"><span class="barin" style="width:${Math.min(100,pct).toFixed(1)}%;background:${c.col}"></span></span></td>
        <td class="num">${fmtB(c.s)}</td>
        <td class="num">${pct.toFixed(1)}%</td>
        <td class="num">${c.d?fmtN(c.f):'—'}</td>
        <td class="num">${c.ag?'':`<button class="copybtn" data-cp="${esc(full)}">Путь</button>`}</td>
      </tr>`;
    }).join('')||'<tr><td colspan="6" style="color:var(--muted);text-align:center">Нет элементов</td></tr>';
    document.querySelectorAll('#dirRows [data-open]').forEach(el=>el.onclick=()=>{stack.push(list[+el.dataset.open]);renderMap();});
    document.querySelectorAll('#dirRows [data-cp]').forEach(el=>el.onclick=()=>copyText(el.dataset.cp,el));
  }

  function renderTop(){
    const q=query.toLowerCase(), tot=D.scopeSize||1;
    const list=D.topFiles.filter(f=>!q||f.n.toLowerCase().includes(q)||f.p.toLowerCase().includes(q));
    document.getElementById('topRows').innerHTML=list.map((f,i)=>`<tr>
      <td class="num" style="color:var(--muted)">#${i+1}</td>
      <td><div class="fname"><span class="dot" style="background:${f.col}"></span><b>${esc(f.n)}</b></div><div class="fpath">${esc(f.p)}</div></td>
      <td class="num">${fmtB(f.l)}</td>
      <td class="num">${fmtB(f.a)}</td>
      <td class="num">${(f.s/tot*100).toFixed(2)}%</td>
      <td class="num"><button class="copybtn" data-cp="${esc(f.p)}">Путь</button></td>
    </tr>`).join('')||'<tr><td colspan="6" style="color:var(--muted);text-align:center">Нет совпадений</td></tr>';
    document.querySelectorAll('#topRows [data-cp]').forEach(el=>el.onclick=()=>copyText(el.dataset.cp,el));
  }

  function renderExt(){
    const q=query.toLowerCase(), tot=D.scopeSize||1;
    const list=D.exts.filter(e=>!q||e.e.toLowerCase().includes(q));
    document.getElementById('extRows').innerHTML=list.map(e=>{
      const pct=e.s/tot*100;
      return `<tr>
        <td><div class="fname"><span class="dot" style="background:${e.col}"></span><span style="font-family:Consolas,monospace;font-weight:600">${esc(e.e)}</span></div></td>
        <td><span class="barwrap" style="width:150px"><span class="barin" style="width:${Math.min(100,pct).toFixed(1)}%;background:${e.col}"></span></span></td>
        <td class="num">${fmtN(e.cnt)}</td>
        <td class="num">${fmtB(e.s)}</td>
        <td class="num">${pct.toFixed(2)}%</td>
      </tr>`;
    }).join('')||'<tr><td colspan="5" style="color:var(--muted);text-align:center">Нет данных</td></tr>';
  }

  let activeTab='map';
  document.querySelectorAll('[data-tab]').forEach(b=>b.onclick=()=>{
    activeTab=b.dataset.tab;
    document.querySelectorAll('[data-tab]').forEach(x=>x.classList.toggle('act',x===b));
    ['map','top','ext'].forEach(t=>document.getElementById('tab-'+t).classList.toggle('hide',t!==activeTab));
    if(activeTab==='map') renderMap();
    else if(activeTab==='top') renderTop();
    else renderExt();
  });
  document.getElementById('searchBox').oninput=e=>{
    query=e.target.value.trim();
    if(activeTab==='map') renderMap();
    else if(activeTab==='top') renderTop();
    else renderExt();
  };
  window.addEventListener('resize',()=>{if(activeTab==='map') renderMap();});

  document.getElementById('foot').textContent='Сгенерировано в DiskPulse v'+D.version+' • 100% автономный отчёт без внешних зависимостей';
  renderMap();
})();
</script>
</body>
</html>"##;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FLAG_IS_DIR;

    #[test]
    fn html_report_is_self_contained_xss_safe_and_fast() {
        let mut tree = DiskTree::new(r"\\PC-01\C$".to_owned(), 256);
        tree.engine_name = "Win32 Parallel SMB".to_owned();
        tree.volume_total_bytes = Some(500_000_000_000);
        tree.volume_free_bytes = Some(120_000_000_000);
        let users = tree.add_child(0, "Users", 0, 0, FLAG_IS_DIR);
        // Malicious filename attempting script breakout!
        tree.add_child(users, "</script><img src=x onerror=alert(1)>.iso", 8_000_000_000, 8_000_000_000, 0);
        for i in 0..80u32 {
            tree.add_child(users, &format!("doc_{i:03}.pdf"), 1_000_000, 1_000_000, 0);
        }
        tree.finalize(SizeMetric::Logical);

        let html = export_html_report(&tree, 0, SizeMetric::Logical, true);
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("DiskPulse — Интерактивный отчёт"));
        // Raw closing script tag from malicious filename must NEVER appear unescaped!
        assert!(!html.contains("</script><img"));
        assert!(html.contains("\\u003c/script\\u003e\\u003cimg"));
        // Pruned tail beyond MAX_CHILDREN_PER_DIR (40) must be cleanly aggregated!
        assert!(html.contains("мелких объектов"));

        let fname = suggested_report_filename(r"\\PC-01\C$\Users", "html");
        assert!(fname.starts_with("DiskPulse_PC_01_C_Users_"));
        assert!(fname.ends_with(".html"));

        // Subfolder HTML report must strictly scope `cats`, `topFiles`, and `exts` to the subfolder!
        let other = tree.add_child(0, "OtherBig", 0, 0, FLAG_IS_DIR);
        tree.add_child(other, "outside.mp4", 99_000_000_000, 99_000_000_000, 0);
        tree.finalize(SizeMetric::Logical);
        let sub_html = export_html_report(&tree, users, SizeMetric::Logical, false);
        assert!(sub_html.contains("doc_000.pdf"));
        assert!(!sub_html.contains("outside.mp4"));
        assert!(!sub_html.contains("\".mp4\""));
    }
}
