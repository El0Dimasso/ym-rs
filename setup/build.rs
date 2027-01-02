//! Embeds the setup icon, version info and manifest without windres/rc.exe.
//!
//! The GNU toolchain here ships no resource compiler, so this script builds a
//! tiny COFF object with a `.rsrc` section (RT_ICON + RT_GROUP_ICON +
//! RT_VERSION + RT_MANIFEST) by hand and passes it to the linker through
//! `cargo:rustc-link-arg`.

use std::env;
use std::fs;
use std::path::PathBuf;

struct Frame {
    width: u8,
    height: u8,
    data: Vec<u8>,
}

fn parse_ico(bytes: &[u8]) -> Vec<Frame> {
    if bytes.len() < 6 {
        return Vec::new();
    }
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    let mut frames = Vec::with_capacity(count);
    for i in 0..count {
        let off = 6 + 16 * i;
        if off + 16 > bytes.len() {
            break;
        }
        let width = bytes[off];
        let height = bytes[off + 1];
        let size = u32::from_le_bytes([bytes[off + 8], bytes[off + 9], bytes[off + 10], bytes[off + 11]]) as usize;
        let ofs = u32::from_le_bytes([bytes[off + 12], bytes[off + 13], bytes[off + 14], bytes[off + 15]]) as usize;
        if ofs.checked_add(size).map_or(true, |end| end > bytes.len()) {
            continue;
        }
        frames.push(Frame {
            width,
            height,
            data: bytes[ofs..ofs + size].to_vec(),
        });
    }
    frames
}

fn align4(v: usize) -> usize {
    (v + 3) & !3
}

fn push_utf16(out: &mut Vec<u8>, s: &str) {
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
}

fn pad4(out: &mut Vec<u8>) {
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

/// One VS_VERSIONINFO block: header + key + value + child blocks.
fn version_block(value_len: u16, ty: u16, key: &str, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&0u16.to_le_bytes()); // wLength placeholder
    b.extend_from_slice(&value_len.to_le_bytes());
    b.extend_from_slice(&ty.to_le_bytes());
    push_utf16(&mut b, key);
    pad4(&mut b);
    b.extend_from_slice(value);
    pad4(&mut b);
    for child in children {
        b.extend_from_slice(child);
        pad4(&mut b);
    }
    let len = b.len().min(u16::MAX as usize) as u16;
    b[0..2].copy_from_slice(&len.to_le_bytes());
    b
}

fn string_value(value: &str) -> Vec<u8> {
    let mut b = Vec::new();
    push_utf16(&mut b, value);
    b
}

fn version_string(key: &str, value: &str) -> Vec<u8> {
    let val = string_value(value);
    version_block(val.len().min(u16::MAX as usize) as u16, 1, key, &val, &[])
}

fn version_info_blob(version: &str) -> Vec<u8> {
    let parts: Vec<u32> = version
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .filter_map(|p| p.parse::<u32>().ok())
        .collect();
    let major = parts.first().copied().unwrap_or(0) & 0xFFFF;
    let minor = parts.get(1).copied().unwrap_or(0) & 0xFFFF;
    let patch = parts.get(2).copied().unwrap_or(0) & 0xFFFF;
    let build = parts.get(3).copied().unwrap_or(0) & 0xFFFF;
    let ver_ms = (major << 16) | minor;
    let ver_ls = (patch << 16) | build;
    let ver_text = format!("{major}.{minor}.{patch}.{build}");

    let mut fixed = Vec::with_capacity(52);
    for d in [
        0xFEEF_04BDu32,
        0x0001_0000,
        ver_ms,
        ver_ls,
        ver_ms,
        ver_ls,
        0x3F,
        0,
        0x0004_0004, // VOS_NT_WINDOWS32
        1,           // VFT_APP
        0,
        0,
        0,
    ] {
        fixed.extend_from_slice(&d.to_le_bytes());
    }

    let strings = [
        ("CompanyName", "El0Dimasso"),
        ("FileDescription", "ym-rs - setup program"),
        ("FileVersion", ver_text.as_str()),
        ("InternalName", "ym-rs"),
        ("LegalCopyright", "Copyright (c) 2026 El0Dimasso. MIT License."),
        ("OriginalFilename", "ym-rs-setup.exe"),
        ("ProductName", "ym-rs installer"),
        ("ProductVersion", version),
    ];
    let string_children: Vec<Vec<u8>> = strings
        .iter()
        .map(|(k, v)| version_string(k, v))
        .collect();
    let string_table = version_block(0, 1, "040904b0", &[], &string_children);
    let string_file_info = version_block(0, 1, "StringFileInfo", &[], &[string_table]);

    let mut translation = Vec::with_capacity(4);
    translation.extend_from_slice(&0x0409u16.to_le_bytes());
    translation.extend_from_slice(&0x04B0u16.to_le_bytes());
    let var = version_block(4, 0, "Translation", &translation, &[]);
    let var_file_info = version_block(0, 0, "VarFileInfo", &[], &[var]);

    version_block(52, 0, "VS_VERSION_INFO", &fixed, &[string_file_info, var_file_info])
}

fn manifest_blob(version: &str) -> Vec<u8> {
    let ver = format!("{version}.0");
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
<assembly xmlns=\"urn:schemas-microsoft-com:asm.v1\" manifestVersion=\"1.0\">\r\n\
  <assemblyIdentity type=\"win32\" name=\"El0Dimasso.ym-rs\" version=\"{ver}\" processorArchitecture=\"amd64\"/>\r\n\
  <description>ym-rs</description>\r\n\
  <trustInfo xmlns=\"urn:schemas-microsoft-com:asm.v3\">\r\n\
    <security>\r\n\
      <requestedPrivileges>\r\n\
        <requestedExecutionLevel level=\"asInvoker\" uiAccess=\"false\"/>\r\n\
      </requestedPrivileges>\r\n\
    </security>\r\n\
  </trustInfo>\r\n\
  <compatibility xmlns=\"urn:schemas-microsoft-com:compatibility.v1\">\r\n\
    <application>\r\n\
      <supportedOS Id=\"{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}\"/>\r\n\
    </application>\r\n\
  </compatibility>\r\n\
</assembly>\r\n"
    );
    xml.into_bytes()
}

/// Build a COFF object (x86_64) holding one `.rsrc` section with all resources.
fn rsrc_object(frames: &[Frame], extra: &[(u32, Vec<u8>)]) -> Vec<u8> {
    struct Res {
        ty: u32,
        name: u32,
        data: Vec<u8>,
    }
    let mut res: Vec<Res> = Vec::new();
    for (i, f) in frames.iter().enumerate() {
        res.push(Res {
            ty: 3,
            name: (i + 1) as u32,
            data: f.data.clone(),
        });
    }
    let mut grp = Vec::new();
    grp.extend_from_slice(&0u16.to_le_bytes());
    grp.extend_from_slice(&1u16.to_le_bytes());
    grp.extend_from_slice(&(frames.len() as u16).to_le_bytes());
    for (i, f) in frames.iter().enumerate() {
        grp.push(f.width);
        grp.push(f.height);
        grp.push(0);
        grp.push(0);
        grp.extend_from_slice(&1u16.to_le_bytes());
        grp.extend_from_slice(&32u16.to_le_bytes());
        grp.extend_from_slice(&(f.data.len() as u32).to_le_bytes());
        grp.extend_from_slice(&((i + 1) as u16).to_le_bytes());
    }
    if !frames.is_empty() {
        res.push(Res {
            ty: 14,
            name: 1,
            data: grp,
        });
    }
    for (ty, data) in extra {
        res.push(Res {
            ty: *ty,
            name: 1,
            data: data.clone(),
        });
    }
    res.sort_by_key(|r| (r.ty, r.name));

    // Group by type.
    let mut types: Vec<(u32, Vec<usize>)> = Vec::new();
    for (i, r) in res.iter().enumerate() {
        match types.last_mut() {
            Some((ty, idxs)) if *ty == r.ty => idxs.push(i),
            _ => types.push((r.ty, vec![i])),
        }
    }
    let t_count = types.len();
    let n_count = res.len();

    // Directory layout offsets.
    let off_root = 0usize;
    let off_type_entries = 16usize;
    let mut cursor = align4(off_type_entries + 8 * t_count);
    let mut type_dir_off = Vec::with_capacity(t_count);
    for (_, idxs) in &types {
        type_dir_off.push(cursor);
        cursor = align4(cursor + 16 + 8 * idxs.len());
    }
    let mut name_dir_off = vec![0usize; n_count];
    for (t, (_, idxs)) in types.iter().enumerate() {
        let _ = t;
        for &ri in idxs {
            name_dir_off[ri] = cursor;
            cursor = align4(cursor + 16 + 8);
        }
    }
    let mut data_entry_off = vec![0usize; n_count];
    for i in 0..n_count {
        data_entry_off[i] = cursor;
        cursor = align4(cursor + 16);
    }
    let mut blob_off = vec![0usize; n_count];
    for i in 0..n_count {
        blob_off[i] = cursor;
        cursor = align4(cursor + res[i].data.len());
    }
    let total = cursor.max(4);
    let mut sec = vec![0u8; total];

    let mut write_dir = |at: usize, entries: &[(u32, u32)]| {
        sec[at + 14..at + 16].copy_from_slice(&(entries.len() as u16).to_le_bytes());
        for (k, (id, target)) in entries.iter().enumerate() {
            let e = at + 16 + 8 * k;
            sec[e..e + 4].copy_from_slice(&id.to_le_bytes());
            sec[e + 4..e + 8].copy_from_slice(&target.to_le_bytes());
        }
    };

    let root_entries: Vec<(u32, u32)> = types
        .iter()
        .enumerate()
        .map(|(t, (ty, _))| (*ty, 0x8000_0000 | type_dir_off[t] as u32))
        .collect();
    write_dir(off_root, &root_entries);
    for (t, (_, idxs)) in types.iter().enumerate() {
        let entries: Vec<(u32, u32)> = idxs
            .iter()
            .map(|&ri| (res[ri].name, 0x8000_0000 | name_dir_off[ri] as u32))
            .collect();
        write_dir(type_dir_off[t], &entries);
    }
    for i in 0..n_count {
        write_dir(name_dir_off[i], &[(0, data_entry_off[i] as u32)]);
    }

    // Data entries use section-relative addends fixed by ADDR32NB relocations.
    let mut reloc_offsets = Vec::with_capacity(n_count);
    for i in 0..n_count {
        let at = data_entry_off[i];
        sec[at..at + 4].copy_from_slice(&(blob_off[i] as u32).to_le_bytes());
        sec[at + 4..at + 8].copy_from_slice(&(res[i].data.len() as u32).to_le_bytes());
        reloc_offsets.push(at as u32);
        sec[blob_off[i]..blob_off[i] + res[i].data.len()].copy_from_slice(&res[i].data);
    }

    // --- COFF object ---
    const FILE_HDR: usize = 20;
    const SEC_HDR: usize = 40;
    let raw_ptr = align4(FILE_HDR + SEC_HDR);
    let raw_size = align4(sec.len());
    let reloc_ptr = raw_ptr + raw_size;
    let reloc_size = 10 * reloc_offsets.len();
    let sym_ptr = reloc_ptr + reloc_size;
    let sym_size = 18;
    let total_obj = sym_ptr + sym_size;

    let mut obj = vec![0u8; total_obj];
    obj[0..2].copy_from_slice(&0x8664u16.to_le_bytes());
    obj[2..4].copy_from_slice(&1u16.to_le_bytes());
    obj[8..12].copy_from_slice(&(sym_ptr as u32).to_le_bytes());
    obj[12..16].copy_from_slice(&1u32.to_le_bytes());
    let sh = FILE_HDR;
    obj[sh..sh + 5].copy_from_slice(b".rsrc");
    obj[sh + 16..sh + 20].copy_from_slice(&(sec.len() as u32).to_le_bytes());
    obj[sh + 20..sh + 24].copy_from_slice(&(raw_ptr as u32).to_le_bytes());
    obj[sh + 24..sh + 28].copy_from_slice(&(reloc_ptr as u32).to_le_bytes());
    obj[sh + 32..sh + 34].copy_from_slice(&(reloc_offsets.len() as u16).to_le_bytes());
    obj[sh + 36..sh + 40].copy_from_slice(&0x4030_0040u32.to_le_bytes());
    obj[raw_ptr..raw_ptr + sec.len()].copy_from_slice(&sec);
    for (k, ro) in reloc_offsets.iter().enumerate() {
        let at = reloc_ptr + 10 * k;
        obj[at..at + 4].copy_from_slice(&ro.to_le_bytes());
        obj[at + 8..at + 10].copy_from_slice(&3u16.to_le_bytes());
    }
    obj[sym_ptr..sym_ptr + 5].copy_from_slice(b".rsrc");
    obj[sym_ptr + 12..sym_ptr + 14].copy_from_slice(&1i16.to_le_bytes());
    obj[sym_ptr + 16] = 3;
    obj
}

fn main() {
    println!("cargo:rerun-if-changed=../ym.ico");
    println!("cargo:rerun-if-changed=build.rs");
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ico = manifest.parent().map(|p| p.join("ym.ico")).unwrap_or_else(|| manifest.join("ym.ico"));
    let frames = if ico.exists() {
        parse_ico(&fs::read(&ico).expect("read ym.ico"))
    } else {
        Vec::new()
    };
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());
    let extra = vec![
        (16u32, version_info_blob(&version)),
        (24u32, manifest_blob(&version)),
    ];
    let obj = rsrc_object(&frames, &extra);
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let obj_path = out_dir.join("ym_setup_resources.o");
    fs::write(&obj_path, &obj).expect("write ym_resources.o");
    println!("cargo:rustc-link-arg={}", obj_path.display());
}
