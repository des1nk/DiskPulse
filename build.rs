use std::env;
use std::fs;
use std::path::PathBuf;

/// Pure-Rust build script that generates a crisp multi-resolution DiskPulse `.ico`
/// (16x16, 32x32, 48x48, 256x256 BMP/DIB icons) and compiles a spec-compliant Windows x86_64
/// COFF `.rsrc` object file containing `RT_ICON`, `RT_GROUP_ICON`, and `RT_VERSION` (`VS_VERSIONINFO`).
///
/// Works seamlessly on MSVC, GNU, and `gnullvm` (`rust-lld`) with ZERO external `rc.exe` or `windres.exe`!
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if target_os != "windows" || target_arch != "x86_64" {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));

    // 1. Render crisp 32-bit BGRA DIB icons (16, 32, 48, 128) — universally supported by all Windows shells!
    let sizes: [u32; 4] = [16, 32, 48, 128];
    let dib_icons: Vec<(u32, Vec<u8>)> = sizes
        .iter()
        .map(|&sz| (sz, render_icon_dib(sz)))
        .collect();

    // Also save standalone assets/diskpulse.ico for repo convenience if needed
    let ico_bytes = build_ico_file(&dib_icons);
    let _ = fs::write(out_dir.join("diskpulse.ico"), &ico_bytes);

    // 2. Build RT_GROUP_ICON (type 14, id 1) & RT_VERSION (type 16, id 1)
    let group_icon = build_group_icon(&dib_icons);
    let version_info = build_version_info();

    // 3. Assemble resource entries: (type_id, name_id, lang_id, data)
    let mut resources: Vec<(u32, u32, u32, Vec<u8>)> = Vec::new();
    for (idx, (_, dib)) in dib_icons.iter().enumerate() {
        resources.push((3, (idx + 1) as u32, 0x0409, dib.clone())); // RT_ICON = 3
    }
    resources.push((14, 1, 0x0409, group_icon)); // RT_GROUP_ICON = 14
    resources.push((16, 1, 0x0409, version_info)); // RT_VERSION = 16

    // 4. Emit valid x86_64 COFF object with `.rsrc` section + IMAGE_REL_AMD64_ADDR32NB relocations
    let coff = build_rsrc_coff(&resources);
    let obj_path = out_dir.join("diskpulse_rsrc.o");
    fs::write(&obj_path, &coff).expect("write COFF resource object");

    println!("cargo:rustc-link-arg-bin=diskpulse={}", obj_path.display());
}

/// Render DiskPulse's modern rounded obsidian + 4-tile treemap icon as a Windows ICON DIB
/// (40-byte BITMAPINFOHEADER + bottom-up 32-bit BGRA pixels + 1-bit AND mask).
fn render_icon_dib(size: u32) -> Vec<u8> {
    let w = size as usize;
    let h = size as usize;
    let s = size as f32;

    // Supersample 4x4 per pixel for silky-smooth anti-aliased rounded corners at every icon size!
    let mut rgba = vec![0u8; w * h * 4];
    for py in 0..h {
        for px in 0..w {
            let mut acc = [0.0_f32; 4];
            for sy in 0..4 {
                for sx in 0..4 {
                    let u = (px as f32 + (sx as f32 + 0.5) * 0.25) / s;
                    let v = (py as f32 + (sy as f32 + 0.5) * 0.25) / s;
                    let sample = sample_icon(u, v);
                    let a = sample[3];
                    acc[0] += sample[0] * a;
                    acc[1] += sample[1] * a;
                    acc[2] += sample[2] * a;
                    acc[3] += a;
                }
            }
            let alpha = (acc[3] / 16.0).clamp(0.0, 1.0);
            let idx = (py * w + px) * 4;
            if alpha > 0.001 {
                rgba[idx] = ((acc[0] / acc[3]).clamp(0.0, 1.0) * 255.0).round() as u8;
                rgba[idx + 1] = ((acc[1] / acc[3]).clamp(0.0, 1.0) * 255.0).round() as u8;
                rgba[idx + 2] = ((acc[2] / acc[3]).clamp(0.0, 1.0) * 255.0).round() as u8;
                rgba[idx + 3] = (alpha * 255.0).round() as u8;
            }
        }
    }

    // Build Windows DIB (BITMAPINFOHEADER + bottom-up BGRA + AND mask)
    let and_stride = ((w + 31) / 32) * 4;
    let and_size = and_stride * h;
    let xor_size = w * h * 4;
    let mut dib = Vec::with_capacity(40 + xor_size + and_size);

    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&(w as i32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&((h * 2) as i32).to_le_bytes()); // biHeight = 2*H (XOR + AND)
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    dib.extend_from_slice(&((xor_size + and_size) as u32).to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    dib.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    // Bottom-up BGRA pixel array
    for y in (0..h).rev() {
        for x in 0..w {
            let i = (y * w + x) * 4;
            dib.push(rgba[i + 2]); // B
            dib.push(rgba[i + 1]); // G
            dib.push(rgba[i]);     // R
            dib.push(rgba[i + 3]); // A
        }
    }

    // Bottom-up 1-bit AND mask (bit=1 where transparent)
    let mut and_mask = vec![0u8; and_size];
    for y in 0..h {
        let src_y = h - 1 - y;
        for x in 0..w {
            let alpha = rgba[(src_y * w + x) * 4 + 3];
            if alpha < 16 {
                and_mask[y * and_stride + (x / 8)] |= 1 << (7 - (x % 8));
            }
        }
    }
    dib.extend_from_slice(&and_mask);
    dib
}

/// Evaluate anti-aliased RGBA color in normalized `[0, 1]^2` icon coordinates.
fn sample_icon(u: f32, v: f32) -> [f32; 4] {
    // Rounded outer squircle card with subtle border
    let outer = rounded_rect_sdf(u, v, 0.04, 0.04, 0.96, 0.96, 0.21);
    if outer > 0.0 {
        return [0.0, 0.0, 0.0, 0.0];
    }

    // Subtle dark-slate vertical gradient background + hairline outer rim
    let bg_r = 15.0 + v * 7.0;
    let bg_g = 20.0 + v * 9.0;
    let bg_b = 31.0 + v * 12.0;
    let mut col = if outer > -0.028 {
        // Subtle glowing rim
        [52.0 / 255.0, 68.0 / 255.0, 96.0 / 255.0, 1.0]
    } else {
        [bg_r / 255.0, bg_g / 255.0, bg_b / 255.0, 1.0]
    };

    // 4 stylized cushion treemap tiles
    let tiles: [(f32, f32, f32, f32, [f32; 3]); 4] = [
        (0.14, 0.14, 0.54, 0.60, [82.0, 145.0, 255.0]),  // Electric Blue (top-left main)
        (0.59, 0.14, 0.86, 0.44, [232.0, 158.0, 56.0]),  // Amber Gold (top-right)
        (0.59, 0.49, 0.86, 0.86, [52.0, 184.0, 132.0]),  // Emerald (bottom-right)
        (0.14, 0.65, 0.54, 0.86, [224.0, 88.0, 112.0]),  // Coral Rose (bottom-left)
    ];

    for (x0, y0, x1, y1, rgb) in tiles {
        let d = rounded_rect_sdf(u, v, x0, y0, x1, y1, 0.065);
        if d <= 0.0 {
            // Subtle top-down cushion sheen inside each tile
            let t = ((v - y0) / (y1 - y0)).clamp(0.0, 1.0);
            let boost = 1.12 - t * 0.22;
            col = [
                (rgb[0] * boost / 255.0).clamp(0.0, 1.0),
                (rgb[1] * boost / 255.0).clamp(0.0, 1.0),
                (rgb[2] * boost / 255.0).clamp(0.0, 1.0),
                1.0,
            ];
            break;
        }
    }

    col
}

fn rounded_rect_sdf(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hx = (x1 - x0) * 0.5 - r;
    let hy = (y1 - y0) * 0.5 - r;
    let dx = (x - cx).abs() - hx;
    let dy = (y - cy).abs() - hy;
    let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
    let inside = dx.max(dy).min(0.0);
    outside + inside - r
}

fn build_ico_file(icons: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let count = icons.len() as u16;
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = ICO
    out.extend_from_slice(&count.to_le_bytes());

    let mut offset = 6 + icons.len() * 16;
    for (sz, data) in icons {
        let dim = if *sz >= 256 { 0u8 } else { *sz as u8 };
        out.push(dim);
        out.push(dim);
        out.push(0); // color count
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bpp
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += data.len();
    }
    for (_, data) in icons {
        out.extend_from_slice(data);
    }
    out
}

fn build_group_icon(icons: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = ICO
    out.extend_from_slice(&(icons.len() as u16).to_le_bytes());
    for (idx, (sz, data)) in icons.iter().enumerate() {
        let dim = if *sz >= 256 { 0u8 } else { *sz as u8 };
        out.push(dim);
        out.push(dim);
        out.push(0);
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bpp
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&((idx + 1) as u16).to_le_bytes()); // nID -> RT_ICON id
    }
    out
}

/// Build standard Windows `VS_VERSIONINFO` binary block for Explorer File Properties.
fn build_version_info() -> Vec<u8> {
    let major: u32 = env::var("CARGO_PKG_VERSION_MAJOR")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let minor: u32 = env::var("CARGO_PKG_VERSION_MINOR")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2);
    let patch: u32 = env::var("CARGO_PKG_VERSION_PATCH")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let pkg_ver = env::var("CARGO_PKG_VERSION")
        .unwrap_or_else(|_| format!("{major}.{minor}.{patch}"));
    let file_ver_str = format!("{major}.{minor}.{patch}.0");
    let ver_ms: u32 = ((major & 0xFFFF) << 16) | (minor & 0xFFFF);
    let ver_ls: u32 = (patch & 0xFFFF) << 16;

    // VS_FIXEDFILEINFO (52 bytes)
    let mut fixed = Vec::with_capacity(52);
    fixed.extend_from_slice(&0xFEEF_04BDu32.to_le_bytes()); // dwSignature
    fixed.extend_from_slice(&0x0001_0000u32.to_le_bytes()); // dwStrucVersion
    fixed.extend_from_slice(&ver_ms.to_le_bytes()); // dwFileVersionMS
    fixed.extend_from_slice(&ver_ls.to_le_bytes()); // dwFileVersionLS
    fixed.extend_from_slice(&ver_ms.to_le_bytes()); // dwProductVersionMS
    fixed.extend_from_slice(&ver_ls.to_le_bytes()); // dwProductVersionLS
    fixed.extend_from_slice(&0x3Fu32.to_le_bytes()); // dwFileFlagsMask
    fixed.extend_from_slice(&0u32.to_le_bytes()); // dwFileFlags
    fixed.extend_from_slice(&0x0004_0004u32.to_le_bytes()); // dwFileOS = VOS_NT_WINDOWS32
    fixed.extend_from_slice(&1u32.to_le_bytes()); // dwFileType = VFT_APP
    fixed.extend_from_slice(&0u32.to_le_bytes()); // dwFileSubtype
    fixed.extend_from_slice(&0u32.to_le_bytes()); // dwFileDateMS
    fixed.extend_from_slice(&0u32.to_le_bytes()); // dwFileDateLS

    let entries = [
        ("CompanyName", "DiskPulse"),
        ("FileDescription", "DiskPulse — Портативный анализатор дискового пространства"),
        ("FileVersion", file_ver_str.as_str()),
        ("InternalName", "DiskPulse"),
        ("LegalCopyright", "MIT License © 2026 des1nk"),
        ("OriginalFilename", "DiskPulse.exe"),
        ("ProductName", "DiskPulse"),
        ("ProductVersion", pkg_ver.as_str()),
    ];

    let mut string_children = Vec::new();
    for (k, v) in entries {
        pad4(&mut string_children);
        string_children.extend_from_slice(&ver_string_block(k, v));
    }
    let string_table = ver_node("040904B0", 1, &[], &string_children);
    let string_file_info = ver_node("StringFileInfo", 1, &[], &string_table);

    let translation = [0x09u8, 0x04, 0xB0, 0x04]; // 0x0409 (EN-US), 0x04B0 (Unicode UTF-16)
    let var_entry = ver_node("Translation", 0, &translation, &[]);
    let var_file_info = ver_node("VarFileInfo", 1, &[], &var_entry);

    let mut root_children = Vec::new();
    root_children.extend_from_slice(&string_file_info);
    pad4(&mut root_children);
    root_children.extend_from_slice(&var_file_info);

    ver_node("VS_VERSION_INFO", 0, &fixed, &root_children)
}

fn ver_string_block(key: &str, value: &str) -> Vec<u8> {
    let mut val_bytes = Vec::new();
    for u in value.encode_utf16().chain(std::iter::once(0)) {
        val_bytes.extend_from_slice(&u.to_le_bytes());
    }
    // For wType == 1 (text), wValueLength is in UTF-16 code units!
    ver_node_raw(key, 1, (val_bytes.len() / 2) as u16, &val_bytes, &[])
}

fn ver_node(key: &str, w_type: u16, value: &[u8], children: &[u8]) -> Vec<u8> {
    ver_node_raw(key, w_type, value.len() as u16, value, children)
}

fn ver_node_raw(key: &str, w_type: u16, val_len: u16, value: &[u8], children: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(&0u16.to_le_bytes()); // wLength placeholder
    buf.extend_from_slice(&val_len.to_le_bytes());
    buf.extend_from_slice(&w_type.to_le_bytes());
    for u in key.encode_utf16().chain(std::iter::once(0)) {
        buf.extend_from_slice(&u.to_le_bytes());
    }
    pad4(&mut buf);
    buf.extend_from_slice(value);
    if !children.is_empty() {
        pad4(&mut buf);
        buf.extend_from_slice(children);
    }
    let total = buf.len() as u16;
    buf[0..2].copy_from_slice(&total.to_le_bytes());
    buf
}

fn pad4(v: &mut Vec<u8>) {
    while v.len() % 4 != 0 {
        v.push(0);
    }
}

/// Build a valid 64-bit Windows COFF object file containing a `.rsrc` section with a
/// 3-level resource directory tree (Type -> Name/ID -> Language) and `IMAGE_REL_AMD64_ADDR32NB`
/// relocations so both `rust-lld` and MSVC `link.exe` merge it cleanly into the PE `.rsrc` directory.
fn build_rsrc_coff(resources: &[(u32, u32, u32, Vec<u8>)]) -> Vec<u8> {
    // Group by (type_id -> (name_id -> (lang_id, data_idx)))
    use std::collections::BTreeMap;
    let mut tree: BTreeMap<u32, BTreeMap<u32, BTreeMap<u32, usize>>> = BTreeMap::new();
    for (idx, &(t, n, l, _)) in resources.iter().enumerate() {
        tree.entry(t).or_default().entry(n).or_default().insert(l, idx);
    }

    // Precompute exact section offsets of every directory table, data entry, and payload!
    let mut cursor = 0usize;

    // Level 1: Root directory (Types)
    let root_off = cursor;
    cursor += 16 + tree.len() * 8;

    // Level 2: Per-type directories (Names/IDs)
    let mut type_dir_offs: BTreeMap<u32, usize> = BTreeMap::new();
    for (&t, names) in &tree {
        type_dir_offs.insert(t, cursor);
        cursor += 16 + names.len() * 8;
    }

    // Level 3: Per-(type, name) directories (Languages)
    let mut name_dir_offs: BTreeMap<(u32, u32), usize> = BTreeMap::new();
    for (&t, names) in &tree {
        for (&n, langs) in names {
            name_dir_offs.insert((t, n), cursor);
            cursor += 16 + langs.len() * 8;
        }
    }

    // Data entries (16 bytes each)
    let mut data_entry_offs: Vec<usize> = vec![0; resources.len()];
    for idx in 0..resources.len() {
        data_entry_offs[idx] = cursor;
        cursor += 16;
    }

    // Raw payloads (8-byte aligned)
    let mut payload_offs: Vec<usize> = vec![0; resources.len()];
    for (idx, (_, _, _, data)) in resources.iter().enumerate() {
        while cursor % 8 != 0 {
            cursor += 1;
        }
        payload_offs[idx] = cursor;
        cursor += data.len();
    }
    while cursor % 8 != 0 {
        cursor += 1;
    }

    // Populate `.rsrc` section bytes
    let mut rsrc = Vec::with_capacity(cursor);
    assert_eq!(root_off, 0);

    // Emit Root dir
    write_dir_header(&mut rsrc, tree.len() as u16);
    for (&t, _) in &tree {
        rsrc.extend_from_slice(&t.to_le_bytes());
        rsrc.extend_from_slice(&(0x8000_0000u32 | type_dir_offs[&t] as u32).to_le_bytes());
    }

    // Emit Level 2 dirs
    for (&t, names) in &tree {
        assert_eq!(rsrc.len(), type_dir_offs[&t]);
        write_dir_header(&mut rsrc, names.len() as u16);
        for (&n, _) in names {
            rsrc.extend_from_slice(&n.to_le_bytes());
            rsrc.extend_from_slice(&(0x8000_0000u32 | name_dir_offs[&(t, n)] as u32).to_le_bytes());
        }
    }

    // Emit Level 3 dirs
    for (&t, names) in &tree {
        for (&n, langs) in names {
            assert_eq!(rsrc.len(), name_dir_offs[&(t, n)]);
            write_dir_header(&mut rsrc, langs.len() as u16);
            for (&l, &data_idx) in langs {
                rsrc.extend_from_slice(&l.to_le_bytes());
                rsrc.extend_from_slice(&(data_entry_offs[data_idx] as u32).to_le_bytes());
            }
        }
    }

    // Emit IMAGE_RESOURCE_DATA_ENTRY entries + record relocation offsets (each OffsetToData needs IMAGE_REL_AMD64_ADDR32NB!)
    let mut reloc_offsets = Vec::with_capacity(resources.len());
    for (idx, (_, _, _, data)) in resources.iter().enumerate() {
        assert_eq!(rsrc.len(), data_entry_offs[idx]);
        reloc_offsets.push(rsrc.len() as u32);
        rsrc.extend_from_slice(&(payload_offs[idx] as u32).to_le_bytes()); // OffsetToData (relocated to RVA)
        rsrc.extend_from_slice(&(data.len() as u32).to_le_bytes()); // Size
        rsrc.extend_from_slice(&0u32.to_le_bytes()); // CodePage
        rsrc.extend_from_slice(&0u32.to_le_bytes()); // Reserved
    }

    // Emit raw payloads
    for (idx, (_, _, _, data)) in resources.iter().enumerate() {
        while rsrc.len() < payload_offs[idx] {
            rsrc.push(0);
        }
        rsrc.extend_from_slice(data);
    }
    while rsrc.len() % 8 != 0 {
        rsrc.push(0);
    }

    // Assemble x86_64 COFF file:
    // [COFF Header: 20B] [Section Header ".rsrc$01": 40B] [Section Raw Data] [Relocations: 10B * N] [Symbol Table: 18B * 1] [String Table: 4B]
    let raw_data_ptr = 20u32 + 40u32;
    let reloc_ptr = raw_data_ptr + rsrc.len() as u32;
    let num_relocs = reloc_offsets.len() as u16;
    let symtab_ptr = reloc_ptr + (num_relocs as u32) * 10;

    let mut coff = Vec::with_capacity(symtab_ptr as usize + 22);

    // IMAGE_FILE_HEADER (20 bytes)
    coff.extend_from_slice(&0x8664u16.to_le_bytes()); // Machine = IMAGE_FILE_MACHINE_AMD64
    coff.extend_from_slice(&1u16.to_le_bytes()); // NumberOfSections = 1
    coff.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    coff.extend_from_slice(&symtab_ptr.to_le_bytes()); // PointerToSymbolTable
    coff.extend_from_slice(&1u32.to_le_bytes()); // NumberOfSymbols = 1 (section symbol `.rsrc$01`)
    coff.extend_from_slice(&0u16.to_le_bytes()); // SizeOfOptionalHeader
    coff.extend_from_slice(&0u16.to_le_bytes()); // Characteristics

    // IMAGE_SECTION_HEADER (40 bytes) — named ".rsrc$01"
    coff.extend_from_slice(b".rsrc$01"); // Name (8 bytes exact)
    coff.extend_from_slice(&0u32.to_le_bytes()); // VirtualSize (0 in COFF obj)
    coff.extend_from_slice(&0u32.to_le_bytes()); // VirtualAddress
    coff.extend_from_slice(&(rsrc.len() as u32).to_le_bytes()); // SizeOfRawData
    coff.extend_from_slice(&raw_data_ptr.to_le_bytes()); // PointerToRawData
    coff.extend_from_slice(&reloc_ptr.to_le_bytes()); // PointerToRelocations
    coff.extend_from_slice(&0u32.to_le_bytes()); // PointerToLinenumbers
    coff.extend_from_slice(&num_relocs.to_le_bytes()); // NumberOfRelocations
    coff.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    // Characteristics: IMAGE_SCN_CNT_INITIALIZED_DATA | IMAGE_SCN_MEM_READ | IMAGE_SCN_ALIGN_4BYTES
    coff.extend_from_slice(&0x4030_0040u32.to_le_bytes());

    // Section raw data
    coff.extend_from_slice(&rsrc);

    // IMAGE_RELOCATION entries (10 bytes each): Type = 3 (IMAGE_REL_AMD64_ADDR32NB) against symbol 0 (`.rsrc$01`)
    for off in reloc_offsets {
        coff.extend_from_slice(&off.to_le_bytes()); // VirtualAddress (offset within section)
        coff.extend_from_slice(&0u32.to_le_bytes()); // SymbolTableIndex = 0
        coff.extend_from_slice(&3u16.to_le_bytes()); // Type = IMAGE_REL_AMD64_ADDR32NB
    }

    // IMAGE_SYMBOL (18 bytes) — Symbol 0: section `.rsrc$01`
    coff.extend_from_slice(b".rsrc$01"); // ShortName
    coff.extend_from_slice(&0u32.to_le_bytes()); // Value = 0
    coff.extend_from_slice(&1i16.to_le_bytes()); // SectionNumber = 1
    coff.extend_from_slice(&0u16.to_le_bytes()); // Type = 0
    coff.push(3u8); // StorageClass = IMAGE_SYM_CLASS_STATIC
    coff.push(0u8); // NumberOfAuxSymbols = 0

    // COFF String Table (4-byte size = 4, empty)
    coff.extend_from_slice(&4u32.to_le_bytes());

    coff
}

fn write_dir_header(out: &mut Vec<u8>, id_entries: u16) {
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    out.extend_from_slice(&0u16.to_le_bytes()); // MajorVersion
    out.extend_from_slice(&0u16.to_le_bytes()); // MinorVersion
    out.extend_from_slice(&0u16.to_le_bytes()); // NumberOfNamedEntries = 0
    out.extend_from_slice(&id_entries.to_le_bytes()); // NumberOfIdEntries
}
