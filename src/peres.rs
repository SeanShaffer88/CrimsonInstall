//! PE resource stamping (v0.6.0): a pure-Rust resource-section editor
//! so `pack` can stamp a project's identity into the stub before the
//! bundle is appended — no new crates, no external tools.
//!
//! What gets stamped:
//! - `RT_VERSION` is replaced with a `VS_VERSIONINFO` blob carrying
//!   the same six strings `build.rs` generates for template mode
//!   (FileDescription "<Program> Setup", ProductName, FileVersion,
//!   ProductVersion, CompanyName, OriginalFilename).
//! - When the project declares `icon_file`, `RT_GROUP_ICON` and all
//!   `RT_ICON` entries are replaced with the project's `.ico` images
//!   (image bytes copied as stored — PNG or BMP/DIB, never decoded).
//!
//! Everything else in the resource tree (notably `RT_MANIFEST`) is
//! preserved byte-for-byte. The `.rsrc` section is rebuilt at its
//! original RVA; when it grows, the sections after it shift by the
//! growth (file alignment granularity) and their headers, the resource
//! data directory and `SizeOfImage` are fixed up. The PE checksum is
//! zeroed (these exes are unsigned; a stale checksum would be worse).
//!
//! `build.rs` builds the same VERSIONINFO from an `.rc` via windres;
//! [`version_info_blob`] mirrors that output byte-layout. The two
//! implementations point at each other: change one, change both.

/// Resource type ids used here (winnt.h).
pub const RT_ICON: u16 = 3;
pub const RT_GROUP_ICON: u16 = 14;
pub const RT_VERSION: u16 = 16;
pub const RT_MANIFEST: u16 = 24;

// ------------------------------------------------------------------ model

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResKey {
    Id(u16),
    Name(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResNode {
    Dir(Vec<(ResKey, ResNode)>),
    /// Leaf data + its code page.
    Data(Vec<u8>, u32),
}

impl ResNode {
    fn as_dir(&self) -> Option<&Vec<(ResKey, ResNode)>> {
        match self {
            ResNode::Dir(entries) => Some(entries),
            _ => None,
        }
    }
    fn as_dir_mut(&mut self) -> Option<&mut Vec<(ResKey, ResNode)>> {
        match self {
            ResNode::Dir(entries) => Some(entries),
            _ => None,
        }
    }
    /// Find (or create) the child directory for `key`.
    fn child_dir_mut(&mut self, key: &ResKey) -> Result<&mut ResNode, String> {
        let entries = self
            .as_dir_mut()
            .ok_or("resource node is not a directory")?;
        if let Some(pos) = entries.iter().position(|(k, _)| k == key) {
            return Ok(&mut entries[pos].1);
        }
        entries.push((key.clone(), ResNode::Dir(Vec::new())));
        let last = entries.len() - 1;
        Ok(&mut entries[last].1)
    }
    /// Replace (or insert) the child for `key`.
    fn set_child(&mut self, key: ResKey, node: ResNode) -> Result<(), String> {
        let entries = self
            .as_dir_mut()
            .ok_or("resource node is not a directory")?;
        if let Some(pos) = entries.iter().position(|(k, _)| *k == key) {
            entries[pos].1 = node;
        } else {
            entries.push((key, node));
        }
        Ok(())
    }
    fn get_child(&self, key: &ResKey) -> Option<&ResNode> {
        self.as_dir()?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, n)| n)
    }
    fn remove_child(&mut self, key: &ResKey) {
        if let Some(entries) = self.as_dir_mut() {
            entries.retain(|(k, _)| k != key);
        }
    }
}

/// The first (language-neutral or first-language) leaf data under a
/// type/id path, e.g. `resource_data(root, RT_VERSION, 1)`.
fn first_leaf(node: &ResNode) -> Option<(&Vec<u8>, u32)> {
    match node {
        ResNode::Data(data, cp) => Some((data, *cp)),
        ResNode::Dir(entries) => entries.iter().find_map(|(_, n)| first_leaf(n)),
    }
}

// ------------------------------------------------------------------ PE parse

#[derive(Debug, Clone)]
struct Section {
    header_off: usize,
    va: u32,
    virt_size: u32,
    raw_ptr: u32,
    raw_size: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct PeLayout {
    checksum_off: usize,
    size_of_image_off: usize,
    /// File offset of the resource data-directory entry (8 bytes).
    rsrc_dd_off: usize,
    file_alignment: u32,
    section_alignment: u32,
    sections: Vec<Section>,
    rsrc_index: usize,
}

fn rd_u16(b: &[u8], off: usize) -> Result<u16, String> {
    let s = b
        .get(off..off + 2)
        .ok_or_else(|| "unexpected end of file".to_string())?;
    Ok(u16::from_le_bytes(s.try_into().map_err(|_| "bad u16")?))
}
fn rd_u32(b: &[u8], off: usize) -> Result<u32, String> {
    let s = b
        .get(off..off + 4)
        .ok_or_else(|| "unexpected end of file".to_string())?;
    Ok(u32::from_le_bytes(s.try_into().map_err(|_| "bad u32")?))
}
fn wr_u32(b: &mut [u8], off: usize, v: u32) -> Result<(), String> {
    let s = b
        .get_mut(off..off + 4)
        .ok_or_else(|| "unexpected end of file".to_string())?;
    s.copy_from_slice(&v.to_le_bytes());
    Ok(())
}

fn parse_layout(pe: &[u8]) -> Result<PeLayout, String> {
    if pe.len() < 0x40 || &pe[0..2] != b"MZ" {
        return Err("not a PE file (no MZ header)".to_string());
    }
    let pe_off = rd_u32(pe, 0x3C)? as usize;
    if pe.get(pe_off..pe_off + 4) != Some(b"PE\0\0".as_slice()) {
        return Err("not a PE file (no PE signature)".to_string());
    }
    let coff = pe_off + 4;
    let n_sections = rd_u16(pe, coff + 2)? as usize;
    let opt_size = rd_u16(pe, coff + 16)? as usize;
    let opt = coff + 20;
    let magic = rd_u16(pe, opt)?;
    let dd_base = match magic {
        0x20B => opt + 112, // PE32+
        0x10B => opt + 96,  // PE32
        _ => return Err(format!("unknown optional-header magic {magic:#x}")),
    };
    let rsrc_dd_off = dd_base + 2 * 8;
    let rsrc_rva = rd_u32(pe, rsrc_dd_off)?;
    let section_alignment = rd_u32(pe, opt + 32)?;
    let file_alignment = rd_u32(pe, opt + 36)?;
    if file_alignment == 0 || section_alignment == 0 {
        return Err("PE has zero alignment".to_string());
    }
    let sec_base = opt + opt_size;
    let mut sections = Vec::with_capacity(n_sections);
    for i in 0..n_sections {
        let h = sec_base + i * 40;
        if h + 40 > pe.len() {
            return Err("section table runs past EOF".to_string());
        }
        sections.push(Section {
            header_off: h,
            virt_size: rd_u32(pe, h + 8)?,
            va: rd_u32(pe, h + 12)?,
            raw_size: rd_u32(pe, h + 16)?,
            raw_ptr: rd_u32(pe, h + 20)?,
        });
    }
    let rsrc_index = sections
        .iter()
        .position(|s| {
            rsrc_rva >= s.va && rsrc_rva < s.va.saturating_add(s.virt_size.max(s.raw_size))
        })
        .ok_or("no section contains the resource directory")?;
    if sections[rsrc_index].va != rsrc_rva {
        return Err("resource directory does not start at its section start".to_string());
    }
    Ok(PeLayout {
        checksum_off: opt + 64,
        size_of_image_off: opt + 56,
        rsrc_dd_off,
        file_alignment,
        section_alignment,
        sections,
        rsrc_index,
    })
}

fn rva_to_off(layout: &PeLayout, rva: u32) -> Option<usize> {
    for s in &layout.sections {
        let span = s.virt_size.max(s.raw_size);
        if rva >= s.va && rva < s.va.saturating_add(span) {
            let delta = (rva - s.va) as usize;
            if delta < s.raw_size as usize {
                return Some(s.raw_ptr as usize + delta);
            }
            return None;
        }
    }
    None
}

// ------------------------------------------------------- resource tree build

/// Entry order the PE spec requires inside every resource directory:
/// named (string) entries first, in ordinal (UTF-16 code unit) order,
/// then ID entries in ascending numeric order.
fn key_order(a: &ResKey, b: &ResKey) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (ResKey::Name(x), ResKey::Name(y)) => x.encode_utf16().cmp(y.encode_utf16()),
        (ResKey::Name(_), ResKey::Id(_)) => Ordering::Less,
        (ResKey::Id(_), ResKey::Name(_)) => Ordering::Greater,
        (ResKey::Id(x), ResKey::Id(y)) => x.cmp(y),
    }
}

/// A copy of the tree with every directory's entries in `key_order`.
/// The Windows resource loader binary-searches directory entries, so
/// an unsorted directory can hide entries that are present: stamping
/// removed and re-added RT_ICON, the rebuilt root came out
/// 14, 16, 24, 3, and LoadIconW missed the icon entirely (v0.6.1 fix).
fn sorted_tree(node: &ResNode) -> ResNode {
    match node {
        ResNode::Data(..) => node.clone(),
        ResNode::Dir(entries) => {
            let mut children: Vec<(ResKey, ResNode)> = entries
                .iter()
                .map(|(k, c)| (k.clone(), sorted_tree(c)))
                .collect();
            children.sort_by(|(a, _), (b, _)| key_order(a, b));
            ResNode::Dir(children)
        }
    }
}

/// Serialize a resource tree rooted at `base_rva` (the section RVA).
/// Public so tests can synthesize PE fixtures with the same writer.
/// Deterministic layout: directories in pre-order, then name strings,
/// then data entries, then data blobs (4-byte aligned). Rebuilding an
/// unmodified parsed tree yields an equivalent (not necessarily
/// byte-identical) section; directory entries are always emitted in
/// PE-spec order (see `sorted_tree`), whatever the input order was.
pub fn build_resource_section(root: &ResNode, base_rva: u32) -> Vec<u8> {
    let sorted = sorted_tree(root);
    let root = &sorted;
    // Collect directories in pre-order.
    let mut dirs: Vec<&Vec<(ResKey, ResNode)>> = Vec::new();
    fn collect<'a>(node: &'a ResNode, dirs: &mut Vec<&'a Vec<(ResKey, ResNode)>>) {
        if let ResNode::Dir(entries) = node {
            dirs.push(entries);
            for (_, child) in entries {
                collect(child, dirs);
            }
        }
    }
    collect(root, &mut dirs);
    // Assign offsets.
    let mut dir_off: Vec<usize> = Vec::with_capacity(dirs.len());
    let mut pos = 0usize;
    for entries in &dirs {
        dir_off.push(pos);
        pos += 16 + 8 * entries.len();
    }
    // Name-string offsets, one per named key in traversal order.
    let mut str_offsets: Vec<usize> = Vec::new();
    for entries in &dirs {
        for (key, _) in entries.iter() {
            if let ResKey::Name(s) = key {
                str_offsets.push(pos);
                pos += 2 + 2 * s.encode_utf16().count();
            }
        }
    }
    // Data entries (one per leaf), in traversal order.
    let mut leaf_count = 0usize;
    fn count_leaves(node: &ResNode, n: &mut usize) {
        match node {
            ResNode::Data(..) => *n += 1,
            ResNode::Dir(entries) => entries.iter().for_each(|(_, c)| count_leaves(c, n)),
        }
    }
    count_leaves(root, &mut leaf_count);
    let data_entry_base = pos;
    pos += 16 * leaf_count;
    // Data blobs.
    let mut blob_offsets: Vec<usize> = Vec::new();
    fn assign_blobs(node: &ResNode, pos: &mut usize, out: &mut Vec<usize>) {
        match node {
            ResNode::Data(data, _) => {
                *pos = (*pos + 3) & !3;
                out.push(*pos);
                *pos += data.len();
            }
            ResNode::Dir(entries) => entries.iter().for_each(|(_, c)| assign_blobs(c, pos, out)),
        }
    }
    assign_blobs(root, &mut pos, &mut blob_offsets);

    let mut out = vec![0u8; pos];
    // Directory index lookup by pointer identity via traversal counters.
    let mut dir_counter = 0usize;
    let mut str_counter = 0usize;
    let mut leaf_counter = 0usize;
    #[allow(clippy::too_many_arguments)]
    fn write_dir(
        node: &ResNode,
        base_rva: u32,
        out: &mut [u8],
        dir_off: &[usize],
        str_offsets: &[usize],
        data_entry_base: usize,
        blob_offsets: &[usize],
        dir_counter: &mut usize,
        str_counter: &mut usize,
        leaf_counter: &mut usize,
    ) {
        let ResNode::Dir(entries) = node else {
            return;
        };
        let my_index = *dir_counter;
        *dir_counter += 1;
        let off = dir_off[my_index];
        let named = entries
            .iter()
            .filter(|(k, _)| matches!(k, ResKey::Name(_)))
            .count() as u16;
        let ids = entries.len() as u16 - named;
        out[off + 12..off + 14].copy_from_slice(&named.to_le_bytes());
        out[off + 14..off + 16].copy_from_slice(&ids.to_le_bytes());
        // Child directory offsets need the pre-order index of each
        // child dir: compute by walking the subtree sizes. We instead
        // track a running counter during recursion below — but entries
        // must be written before recursing. Two passes: first reserve
        // child indices in order.
        let mut child_dir_indices: Vec<Option<usize>> = Vec::with_capacity(entries.len());
        {
            // Child dirs appear in pre-order immediately after all
            // dirs of preceding siblings' subtrees; the recursion
            // counter after this dir equals my_index+1 at entry time,
            // and each child subtree consumes its own count. We
            // precompute subtree dir counts.
            fn dir_count(node: &ResNode) -> usize {
                match node {
                    ResNode::Dir(entries) => {
                        1 + entries.iter().map(|(_, c)| dir_count(c)).sum::<usize>()
                    }
                    _ => 0,
                }
            }
            let mut next = my_index + 1;
            for (_, child) in entries.iter() {
                if matches!(child, ResNode::Dir(_)) {
                    child_dir_indices.push(Some(next));
                    next += dir_count(child);
                } else {
                    child_dir_indices.push(None);
                }
            }
        }
        for (i, (key, child)) in entries.iter().enumerate() {
            let eoff = off + 16 + i * 8;
            let name_field: u32 = match key {
                ResKey::Id(id) => *id as u32,
                ResKey::Name(s) => {
                    let soff = str_offsets[*str_counter];
                    *str_counter += 1;
                    // Write the string now.
                    let units: Vec<u16> = s.encode_utf16().collect();
                    out[soff..soff + 2].copy_from_slice(&(units.len() as u16).to_le_bytes());
                    for (j, u) in units.iter().enumerate() {
                        out[soff + 2 + j * 2..soff + 4 + j * 2].copy_from_slice(&u.to_le_bytes());
                    }
                    0x8000_0000 | (soff as u32)
                }
            };
            out[eoff..eoff + 4].copy_from_slice(&name_field.to_le_bytes());
            match child {
                ResNode::Dir(_) => {
                    let cidx = child_dir_indices[i].unwrap_or(0);
                    let coff = dir_off[cidx];
                    out[eoff + 4..eoff + 8]
                        .copy_from_slice(&(0x8000_0000u32 | coff as u32).to_le_bytes());
                }
                ResNode::Data(data, codepage) => {
                    let de_off = data_entry_base + 16 * (*leaf_counter);
                    let blob_off = blob_offsets[*leaf_counter];
                    *leaf_counter += 1;
                    out[eoff + 4..eoff + 8].copy_from_slice(&(de_off as u32).to_le_bytes());
                    out[de_off..de_off + 4]
                        .copy_from_slice(&(base_rva + blob_off as u32).to_le_bytes());
                    out[de_off + 4..de_off + 8].copy_from_slice(&(data.len() as u32).to_le_bytes());
                    out[de_off + 8..de_off + 12].copy_from_slice(&codepage.to_le_bytes());
                    out[blob_off..blob_off + data.len()].copy_from_slice(data);
                }
            }
        }
        for (_, child) in entries.iter() {
            if matches!(child, ResNode::Dir(_)) {
                write_dir(
                    child,
                    base_rva,
                    out,
                    dir_off,
                    str_offsets,
                    data_entry_base,
                    blob_offsets,
                    dir_counter,
                    str_counter,
                    leaf_counter,
                );
            }
        }
    }
    write_dir(
        root,
        base_rva,
        &mut out,
        &dir_off,
        &str_offsets,
        data_entry_base,
        &blob_offsets,
        &mut dir_counter,
        &mut str_counter,
        &mut leaf_counter,
    );
    out
}

// ------------------------------------------------------------------ icons

/// One icon image from an `.ico` file (bytes as stored).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IcoImage {
    /// Width byte from the directory (0 means 256).
    pub width: u8,
    pub height: u8,
    pub color_count: u8,
    pub planes: u16,
    pub bit_count: u16,
    pub data: Vec<u8>,
}

pub fn ico_size_label(width: u8, height: u8) -> String {
    let w = if width == 0 { 256 } else { width as u32 };
    let h = if height == 0 { 256 } else { height as u32 };
    format!("{w}x{h}")
}

/// Parse an `.ico` file (ICONDIR + entries; image bytes copied as
/// stored — PNG or BMP/DIB, never decoded).
pub fn parse_ico(bytes: &[u8]) -> Result<Vec<IcoImage>, String> {
    if bytes.len() < 6 {
        return Err("icon file too small".to_string());
    }
    let reserved = rd_u16(bytes, 0)?;
    let kind = rd_u16(bytes, 2)?;
    let count = rd_u16(bytes, 4)? as usize;
    if reserved != 0 || kind != 1 || count == 0 || count > 64 {
        return Err("not an .ico file (bad ICONDIR header)".to_string());
    }
    let mut images = Vec::with_capacity(count);
    for i in 0..count {
        let e = 6 + i * 16;
        if e + 16 > bytes.len() {
            return Err("icon directory runs past EOF".to_string());
        }
        let size = rd_u32(bytes, e + 8)? as usize;
        let off = rd_u32(bytes, e + 12)? as usize;
        let data = bytes
            .get(off..off + size)
            .ok_or("icon image data out of range")?
            .to_vec();
        images.push(IcoImage {
            width: bytes[e],
            height: bytes[e + 1],
            color_count: bytes[e + 2],
            planes: rd_u16(bytes, e + 4)?,
            bit_count: rd_u16(bytes, e + 6)?,
            data,
        });
    }
    Ok(images)
}

/// Build the `RT_GROUP_ICON` blob for `images`, assigning icon ids
/// starting at `first_id` (the `RT_ICON` leaves use the same ids).
pub fn group_icon_blob(images: &[IcoImage], first_id: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + images.len() * 14);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    for (i, img) in images.iter().enumerate() {
        out.push(img.width);
        out.push(img.height);
        out.push(img.color_count);
        out.push(0);
        out.extend_from_slice(&img.planes.to_le_bytes());
        out.extend_from_slice(&img.bit_count.to_le_bytes());
        out.extend_from_slice(&(img.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(first_id + i as u16).to_le_bytes());
    }
    out
}

// ------------------------------------------------------------- VERSIONINFO

fn version_quad(version: &str) -> (u32, u32, u32, u32) {
    let mut parts = [0u32; 4];
    for (i, p) in version.split('.').take(4).enumerate() {
        parts[i] = p.parse::<u32>().unwrap_or(0);
    }
    (parts[0], parts[1], parts[2], parts[3])
}

fn push_utf16(out: &mut Vec<u8>, s: &str) {
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
}
fn align4(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

/// A `String` structure: header + key + padding + value (UTF-16Z).
/// Lengths are patched by the caller pattern used in
/// [`version_info_blob`] via placeholders.
fn string_entry(key: &str, value: &str) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&[0, 0]); // wLength, patched below
    let val_units = value.encode_utf16().count() as u16 + 1; // incl. NUL
    b.extend_from_slice(&val_units.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // wType = text
    push_utf16(&mut b, key);
    b.extend_from_slice(&[0, 0]); // key NUL
    align4(&mut b);
    push_utf16(&mut b, value);
    b.extend_from_slice(&[0, 0]); // value NUL
    let len = b.len() as u16;
    b[0..2].copy_from_slice(&len.to_le_bytes());
    b
}

/// Build the `VS_VERSIONINFO` blob with the same string set and layout
/// `build.rs` produces through windres for template mode:
/// FileDescription, ProductName, FileVersion, ProductVersion,
/// CompanyName, OriginalFilename (in that order), language 0x0409,
/// code page 1200, Translation (0x0409, 1200). `file_version` is also
/// parsed into the fixed file/product version quads (padded to four
/// numeric parts, like `build.rs`'s `version_quad`).
pub fn version_info_blob(
    file_description: &str,
    product_name: &str,
    file_version: &str,
    product_version: &str,
    company_name: &str,
    original_filename: &str,
) -> Vec<u8> {
    // StringTable. Children are 4-aligned relative to the blob start;
    // the table's own wLength excludes padding after the last child.
    let pairs: [(&str, &str); 6] = [
        ("FileDescription", file_description),
        ("ProductName", product_name),
        ("FileVersion", file_version),
        ("ProductVersion", product_version),
        ("CompanyName", company_name),
        ("OriginalFilename", original_filename),
    ];
    let entries: Vec<Vec<u8>> = pairs.iter().map(|(k, v)| string_entry(k, v)).collect();
    let mut table = Vec::new();
    table.extend_from_slice(&[0, 0]); // wLength placeholder
    table.extend_from_slice(&0u16.to_le_bytes()); // wValueLength
    table.extend_from_slice(&1u16.to_le_bytes()); // wType
    push_utf16(&mut table, "040904b0");
    table.extend_from_slice(&[0, 0]);
    align4(&mut table);
    for (i, e) in entries.iter().enumerate() {
        table.extend_from_slice(e);
        if i + 1 < entries.len() {
            align4(&mut table);
        }
    }
    let tlen = table.len() as u16;
    table[0..2].copy_from_slice(&tlen.to_le_bytes());

    // StringFileInfo wraps the table.
    let mut sfi = Vec::new();
    sfi.extend_from_slice(&[0, 0]);
    sfi.extend_from_slice(&0u16.to_le_bytes());
    sfi.extend_from_slice(&1u16.to_le_bytes());
    push_utf16(&mut sfi, "StringFileInfo");
    sfi.extend_from_slice(&[0, 0]);
    align4(&mut sfi);
    sfi.extend_from_slice(&table);
    let sfi_len = sfi.len() as u16;
    sfi[0..2].copy_from_slice(&sfi_len.to_le_bytes());

    // VarFileInfo with the Translation var.
    let mut var = Vec::new();
    var.extend_from_slice(&36u16.to_le_bytes());
    var.extend_from_slice(&4u16.to_le_bytes());
    var.extend_from_slice(&0u16.to_le_bytes());
    push_utf16(&mut var, "Translation");
    var.extend_from_slice(&[0, 0]);
    align4(&mut var);
    var.extend_from_slice(&0x0409u16.to_le_bytes());
    var.extend_from_slice(&1200u16.to_le_bytes());
    let mut vfi = Vec::new();
    vfi.extend_from_slice(&[0, 0]);
    vfi.extend_from_slice(&0u16.to_le_bytes());
    vfi.extend_from_slice(&1u16.to_le_bytes());
    push_utf16(&mut vfi, "VarFileInfo");
    vfi.extend_from_slice(&[0, 0]);
    align4(&mut vfi);
    vfi.extend_from_slice(&var);
    let vfi_len = vfi.len() as u16;
    vfi[0..2].copy_from_slice(&vfi_len.to_le_bytes());

    // Fixed file info.
    let (a, b, c, d) = version_quad(file_version);
    let fv_ms = (a << 16) | b;
    let fv_ls = (c << 16) | d;
    let (pa, pb, pc, pd) = version_quad(product_version);
    let pv_ms = (pa << 16) | pb;
    let pv_ls = (pc << 16) | pd;
    let mut ffi = Vec::with_capacity(52);
    ffi.extend_from_slice(&0xFEEF_04BDu32.to_le_bytes()); // dwSignature
    ffi.extend_from_slice(&0x0001_0000u32.to_le_bytes()); // dwStrucVersion
    ffi.extend_from_slice(&fv_ms.to_le_bytes());
    ffi.extend_from_slice(&fv_ls.to_le_bytes());
    ffi.extend_from_slice(&pv_ms.to_le_bytes());
    ffi.extend_from_slice(&pv_ls.to_le_bytes());
    ffi.extend_from_slice(&0x3Fu32.to_le_bytes()); // dwFileFlagsMask
    ffi.extend_from_slice(&0u32.to_le_bytes()); // dwFileFlags
    ffi.extend_from_slice(&0x0004_0004u32.to_le_bytes()); // dwFileOS
    ffi.extend_from_slice(&1u32.to_le_bytes()); // dwFileType = application
    ffi.extend_from_slice(&0u32.to_le_bytes()); // dwFileSubtype
    ffi.extend_from_slice(&0u32.to_le_bytes()); // dwFileDateMS
    ffi.extend_from_slice(&0u32.to_le_bytes()); // dwFileDateLS

    let mut root = Vec::new();
    root.extend_from_slice(&[0, 0]); // wLength placeholder
    root.extend_from_slice(&52u16.to_le_bytes()); // wValueLength
    root.extend_from_slice(&0u16.to_le_bytes()); // wType = binary
    push_utf16(&mut root, "VS_VERSION_INFO");
    root.extend_from_slice(&[0, 0]);
    align4(&mut root);
    root.extend_from_slice(&ffi);
    align4(&mut root);
    root.extend_from_slice(&sfi);
    align4(&mut root);
    root.extend_from_slice(&vfi);
    let root_len = root.len() as u16;
    root[0..2].copy_from_slice(&root_len.to_le_bytes());
    root
}

/// Parse the strings out of a `VS_VERSIONINFO` blob (for `inspect`).
/// Returns (key, value) pairs in file order.
pub fn parse_version_strings(blob: &[u8]) -> Vec<(String, String)> {
    fn utf16_at(b: &[u8], mut off: usize) -> (String, usize) {
        let mut units = Vec::new();
        while off + 2 <= b.len() {
            let u = u16::from_le_bytes([b[off], b[off + 1]]);
            off += 2;
            if u == 0 {
                break;
            }
            units.push(u);
        }
        (String::from_utf16_lossy(&units), off)
    }
    fn align(off: usize) -> usize {
        (off + 3) & !3
    }
    let mut out = Vec::new();
    // Walk every structure; String entries have wType 1 and a value
    // length > 0. This is a reader for our own + windres' blobs, not a
    // general resource parser.
    fn walk(b: &[u8], off: usize, end: usize, out: &mut Vec<(String, String)>, depth: usize) {
        if depth > 4 || off + 6 > end || off + 6 > b.len() {
            return;
        }
        let len = u16::from_le_bytes([b[off], b[off + 1]]) as usize;
        if len < 6 || off + len > b.len() + 4 {
            return;
        }
        let vlen = u16::from_le_bytes([b[off + 2], b[off + 3]]) as usize;
        let ty = u16::from_le_bytes([b[off + 4], b[off + 5]]);
        let (key, kend) = utf16_at(b, off + 6);
        let vstart = align(kend);
        if ty == 1
            && vlen > 0
            && key != "StringFileInfo"
            && !key.chars().all(|c| c.is_ascii_hexdigit())
        {
            let (value, _) = utf16_at(b, vstart);
            out.push((key.clone(), value));
            return;
        }
        let mut child = if key == "VS_VERSION_INFO" {
            align(vstart + 52)
        } else {
            vstart
        };
        let struct_end = (off + len).min(end).min(b.len());
        while child + 6 <= struct_end {
            let clen = u16::from_le_bytes([b[child], b[child + 1]]) as usize;
            if clen < 6 {
                break;
            }
            walk(b, child, struct_end, out, depth + 1);
            child += align(clen);
            if child <= off {
                break;
            }
        }
    }
    walk(blob, 0, blob.len(), &mut out, 0);
    out
}

// ------------------------------------------------------------------ stamping

/// Identity to stamp into a stub, mirroring `build.rs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StampIdentity {
    pub file_description: String,
    pub product_name: String,
    pub file_version: String,
    pub product_version: String,
    pub company_name: String,
    pub original_filename: String,
}

fn align_up(v: u32, align: u32) -> u32 {
    v.saturating_add(align - 1) & !(align - 1)
}

/// Parse a PE's whole resource tree.
pub(crate) fn parse_resources(pe: &[u8]) -> Result<(PeLayout, ResNode), String> {
    let layout = parse_layout(pe)?;
    let sec = &layout.sections[layout.rsrc_index];
    let base = sec.raw_ptr as usize;
    if base >= pe.len() {
        return Err("resource section starts past EOF".to_string());
    }
    let root = parse_resource_dir_with_layout(pe, &layout, base, 0, 0)?;
    Ok((layout, root))
}

fn parse_resource_dir_with_layout(
    pe: &[u8],
    layout: &PeLayout,
    base: usize,
    rel: usize,
    depth: usize,
) -> Result<ResNode, String> {
    if depth > 4 {
        return Err("resource tree too deep".to_string());
    }
    let off = base
        .checked_add(rel)
        .filter(|o| *o <= pe.len())
        .ok_or("resource directory offset out of range")?;
    let named = rd_u16(pe, off + 12)? as usize;
    let ids = rd_u16(pe, off + 14)? as usize;
    let count = named + ids;
    if count > 4096 {
        return Err("implausible resource entry count".to_string());
    }
    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let eoff = off + 16 + i * 8;
        let name_raw = rd_u32(pe, eoff)?;
        let data_raw = rd_u32(pe, eoff + 4)?;
        let key = if name_raw & 0x8000_0000 != 0 {
            let soff = base + (name_raw & 0x7FFF_FFFF) as usize;
            let len = rd_u16(pe, soff)? as usize;
            let mut chars = Vec::with_capacity(len);
            for j in 0..len {
                chars.push(rd_u16(pe, soff + 2 + j * 2)?);
            }
            ResKey::Name(String::from_utf16(&chars).map_err(|_| "bad resource name string")?)
        } else {
            ResKey::Id((name_raw & 0xFFFF) as u16)
        };
        let node = if data_raw & 0x8000_0000 != 0 {
            parse_resource_dir_with_layout(
                pe,
                layout,
                base,
                (data_raw & 0x7FFF_FFFF) as usize,
                depth + 1,
            )?
        } else {
            let doff = base + data_raw as usize;
            let data_rva = rd_u32(pe, doff)?;
            let size = rd_u32(pe, doff + 4)? as usize;
            let codepage = rd_u32(pe, doff + 8)?;
            let data_off =
                rva_to_off(layout, data_rva).ok_or("resource data RVA outside the sections")?;
            let data = pe
                .get(data_off..data_off + size)
                .ok_or("resource data runs past EOF")?
                .to_vec();
            ResNode::Data(data, codepage)
        };
        entries.push((key, node));
    }
    Ok(ResNode::Dir(entries))
}

/// Stamp `identity` (always) and `icon` (when given) into a PE,
/// returning the new PE bytes. Idempotent: stamping a stamped PE
/// replaces the same resources again with no growth.
pub fn stamp_pe(
    pe: &[u8],
    identity: &StampIdentity,
    icon: Option<&[IcoImage]>,
) -> Result<Vec<u8>, String> {
    let (layout, mut root) = parse_resources(pe)?;

    // RT_VERSION: replace the first language leaf under type 16 / id 1
    // (create the path when missing).
    let blob = version_info_blob(
        &identity.file_description,
        &identity.product_name,
        &identity.file_version,
        &identity.product_version,
        &identity.company_name,
        &identity.original_filename,
    );
    {
        let type_dir = root.child_dir_mut(&ResKey::Id(RT_VERSION))?;
        let id_dir = type_dir.child_dir_mut(&ResKey::Id(1))?;
        // Preserve the existing language id when there is one.
        let lang = match id_dir.as_dir().and_then(|e| e.first()) {
            Some((k, _)) => k.clone(),
            None => ResKey::Id(1033),
        };
        id_dir.set_child(lang, ResNode::Data(blob, 0))?;
    }

    // Icon: replace RT_ICON wholesale + RT_GROUP_ICON id 1.
    if let Some(images) = icon {
        if images.is_empty() {
            return Err("icon has no images".to_string());
        }
        root.remove_child(&ResKey::Id(RT_ICON));
        let mut icons = ResNode::Dir(Vec::new());
        for (i, img) in images.iter().enumerate() {
            let mut lang_dir = ResNode::Dir(Vec::new());
            lang_dir.set_child(ResKey::Id(1033), ResNode::Data(img.data.clone(), 0))?;
            icons.set_child(ResKey::Id(1 + i as u16), lang_dir)?;
        }
        root.set_child(ResKey::Id(RT_ICON), icons)?;
        let group = group_icon_blob(images, 1);
        let type_dir = root.child_dir_mut(&ResKey::Id(RT_GROUP_ICON))?;
        let id_dir = type_dir.child_dir_mut(&ResKey::Id(1))?;
        let lang = match id_dir.as_dir().and_then(|e| e.first()) {
            Some((k, _)) => k.clone(),
            None => ResKey::Id(1033),
        };
        id_dir.set_child(lang, ResNode::Data(group, 0))?;
    }

    let rsrc = &layout.sections[layout.rsrc_index];
    let new_section = build_resource_section(&root, rsrc.va);
    let new_raw_size = align_up(new_section.len() as u32, layout.file_alignment);
    let old_raw_size = rsrc.raw_size;
    let mut out =
        Vec::with_capacity(pe.len() + (new_raw_size.saturating_sub(old_raw_size)) as usize);
    let raw_ptr = rsrc.raw_ptr as usize;
    out.extend_from_slice(&pe[..raw_ptr]);
    out.extend_from_slice(&new_section);
    out.resize(out.len() + (new_raw_size as usize - new_section.len()), 0);
    let tail_start = raw_ptr + old_raw_size as usize;
    if tail_start <= pe.len() {
        out.extend_from_slice(&pe[tail_start..]);
    }
    let growth = new_raw_size as i64 - old_raw_size as i64;

    // Header fixups in the output.
    let sec = &layout.sections[layout.rsrc_index];
    wr_u32(&mut out, sec.header_off + 8, new_section.len() as u32)?; // VirtualSize
    wr_u32(&mut out, sec.header_off + 16, new_raw_size)?; // SizeOfRawData
    wr_u32(&mut out, layout.rsrc_dd_off, sec.va)?;
    wr_u32(&mut out, layout.rsrc_dd_off + 4, new_section.len() as u32)?;
    if growth != 0 {
        let delta_raw = growth;
        let delta_va = {
            let old_span = align_up(sec.virt_size.max(old_raw_size), layout.section_alignment);
            let new_span = align_up(
                (new_section.len() as u32).max(new_raw_size),
                layout.section_alignment,
            );
            new_span as i64 - old_span as i64
        };
        for (i, s) in layout.sections.iter().enumerate() {
            if i == layout.rsrc_index {
                continue;
            }
            if s.raw_ptr > sec.raw_ptr && s.raw_size > 0 {
                let v = (s.raw_ptr as i64 + delta_raw) as u32;
                wr_u32(&mut out, s.header_off + 20, v)?;
            }
            if s.va > sec.va {
                let v = (s.va as i64 + delta_va) as u32;
                wr_u32(&mut out, s.header_off + 12, v)?;
            }
        }
        // SizeOfImage covers the last section's new end.
        let mut max_end = 0u32;
        for (i, s) in layout.sections.iter().enumerate() {
            let (va, vs) = if i == layout.rsrc_index {
                (s.va, new_section.len() as u32)
            } else if s.va > sec.va {
                ((s.va as i64 + delta_va) as u32, s.virt_size.max(s.raw_size))
            } else {
                (s.va, s.virt_size.max(s.raw_size))
            };
            max_end = max_end.max(va + vs);
        }
        wr_u32(
            &mut out,
            layout.size_of_image_off,
            align_up(max_end, layout.section_alignment),
        )?;
    }
    // Zero the checksum: unsigned exe, the stamped bytes invalidate it
    // anyway and a zero checksum is the documented "not computed" state.
    wr_u32(&mut out, layout.checksum_off, 0)?;
    Ok(out)
}

/// The first leaf data under `type_id` / `id` (any language), e.g.
/// `resource_data(pe, RT_MANIFEST, 1)`. `None` when absent/unparseable.
pub fn resource_data(pe: &[u8], type_id: u16, id: u16) -> Option<Vec<u8>> {
    let (_, root) = parse_resources(pe).ok()?;
    let node = root
        .get_child(&ResKey::Id(type_id))?
        .get_child(&ResKey::Id(id))?;
    first_leaf(node).map(|(data, _)| data.clone())
}

// ------------------------------------------------------------- read-back

/// What `inspect` reports about a PE's stamped identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceSummary {
    /// VERSIONINFO strings in file order (empty when unparseable).
    pub version_strings: Vec<(String, String)>,
    /// Icon size labels from RT_GROUP_ICON ("16x16", ...).
    pub icon_sizes: Vec<String>,
    /// Raw RT_GROUP_ICON blob, for stub-icon comparison.
    pub group_icon: Option<Vec<u8>>,
}

pub fn resource_summary(pe: &[u8]) -> Result<ResourceSummary, String> {
    let (_, root) = parse_resources(pe)?;
    let version_strings = root
        .get_child(&ResKey::Id(RT_VERSION))
        .and_then(|t| t.get_child(&ResKey::Id(1)))
        .and_then(first_leaf)
        .map(|(data, _)| parse_version_strings(data))
        .unwrap_or_default();
    let group_icon = root
        .get_child(&ResKey::Id(RT_GROUP_ICON))
        .and_then(|t| t.get_child(&ResKey::Id(1)))
        .and_then(first_leaf)
        .map(|(data, _)| data.clone());
    let icon_sizes = match &group_icon {
        Some(blob) if blob.len() >= 6 => {
            let count = u16::from_le_bytes([blob[4], blob[5]]) as usize;
            (0..count)
                .filter_map(|i| {
                    let e = 6 + i * 14;
                    let (w, h) = (*blob.get(e)?, *blob.get(e + 1)?);
                    Some(ico_size_label(w, h))
                })
                .collect()
        }
        _ => Vec::new(),
    };
    Ok(ResourceSummary {
        version_strings,
        icon_sizes,
        group_icon,
    })
}
