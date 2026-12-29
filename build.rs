//! Embeds `ym.ico` as the executable icon without windres/rc.exe.
//!
//! The GNU toolchain here ships no resource compiler, so this script builds a
//! tiny COFF object with a `.rsrc` section (RT_ICON + RT_GROUP_ICON) by hand
//! and passes it to the linker through `cargo:rustc-link-arg`.

use std::env;
use std::fs;
use std::path::PathBuf;

struct Frame {
    width: u8,
    height: u8,
    data: Vec<u8>,
}

fn parse_ico(bytes: &[u8]) -> Vec<Frame> {
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    let mut frames = Vec::with_capacity(count);
    for i in 0..count {
        let off = 6 + 16 * i;
        let width = bytes[off];
        let height = bytes[off + 1];
        let size = u32::from_le_bytes([bytes[off + 8], bytes[off + 9], bytes[off + 10], bytes[off + 11]]) as usize;
        let ofs = u32::from_le_bytes([bytes[off + 12], bytes[off + 13], bytes[off + 14], bytes[off + 15]]) as usize;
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

/// Build a COFF object (x86_64) holding one `.rsrc` section for the given icons.
fn rsrc_object(frames: &[Frame]) -> Vec<u8> {
    let n = frames.len();

    // --- resource directory layout ---
    let off_root = 0usize;
    let off_type_icon = 32usize;
    let off_type_group = off_type_icon + (16 + 8 * n);
    let off_name_icons = off_type_group + 24;
    let off_name_group = off_name_icons + 24 * n;
    let off_data_entries = off_name_group + 24;
    let off_blobs = off_data_entries + 16 * (n + 1);

    let mut blob_offsets = Vec::with_capacity(n);
    let mut cursor = off_blobs;
    for f in frames {
        blob_offsets.push(cursor);
        cursor = align4(cursor + f.data.len());
    }
    // GRPICONDIR: reserved, type=1, count, then 14-byte entries (nID instead of offset)
    let mut grp = Vec::new();
    grp.extend_from_slice(&0u16.to_le_bytes());
    grp.extend_from_slice(&1u16.to_le_bytes());
    grp.extend_from_slice(&(n as u16).to_le_bytes());
    for (i, f) in frames.iter().enumerate() {
        grp.push(f.width);
        grp.push(f.height);
        grp.push(0); // color count
        grp.push(0); // reserved
        grp.extend_from_slice(&1u16.to_le_bytes()); // planes
        grp.extend_from_slice(&32u16.to_le_bytes()); // bit count
        grp.extend_from_slice(&(f.data.len() as u32).to_le_bytes());
        grp.extend_from_slice(&((i + 1) as u16).to_le_bytes()); // nID
    }
    let group_blob_off = cursor;
    cursor = align4(cursor + grp.len());
    let total = cursor;

    let mut sec = vec![0u8; total];

    let mut write_dir = |at: usize, id_entries: &[(u32, u32)]| {
        // IMAGE_RESOURCE_DIRECTORY header: 16 bytes, NumberOfIdEntries at +14
        sec[at + 14..at + 16].copy_from_slice(&(id_entries.len() as u16).to_le_bytes());
        for (k, (id, target)) in id_entries.iter().enumerate() {
            let e = at + 16 + 8 * k;
            sec[e..e + 4].copy_from_slice(&id.to_le_bytes());
            sec[e + 4..e + 8].copy_from_slice(&target.to_le_bytes());
        }
    };

    // Root: RT_ICON (3) and RT_GROUP_ICON (14)
    write_dir(
        off_root,
        &[
            (3, 0x8000_0000 | off_type_icon as u32),
            (14, 0x8000_0000 | off_type_group as u32),
        ],
    );
    // RT_ICON: IDs 1..=n -> per-name dirs
    let icon_entries: Vec<(u32, u32)> = (0..n)
        .map(|i| {
            let name_dir = off_name_icons + 24 * i;
            ((i + 1) as u32, 0x8000_0000 | name_dir as u32)
        })
        .collect();
    write_dir(off_type_icon, &icon_entries);
    // RT_GROUP_ICON: ID 1 -> its name dir
    write_dir(
        off_type_group,
        &[(1, 0x8000_0000 | off_name_group as u32)],
    );
    // Language dirs: language 0 -> data entry
    for i in 0..n {
        let at = off_name_icons + 24 * i;
        write_dir(at, &[(0, (off_data_entries + 16 * i) as u32)]);
    }
    write_dir(off_name_group, &[(0, (off_data_entries + 16 * n) as u32)]);

    // Data entries: OffsetToData is a section-relative addend, fixed up by a
    // IMAGE_REL_AMD64_ADDR32NB relocation against `.rsrc`.
    let mut reloc_offsets = Vec::new();
    for i in 0..n {
        let at = off_data_entries + 16 * i;
        sec[at..at + 4].copy_from_slice(&(blob_offsets[i] as u32).to_le_bytes());
        sec[at + 4..at + 8].copy_from_slice(&(frames[i].data.len() as u32).to_le_bytes());
        reloc_offsets.push(at as u32);
    }
    {
        let at = off_data_entries + 16 * n;
        sec[at..at + 4].copy_from_slice(&(group_blob_off as u32).to_le_bytes());
        sec[at + 4..at + 8].copy_from_slice(&(grp.len() as u32).to_le_bytes());
        reloc_offsets.push(at as u32);
    }

    // Blobs
    for (i, f) in frames.iter().enumerate() {
        let at = blob_offsets[i];
        sec[at..at + f.data.len()].copy_from_slice(&f.data);
    }
    sec[group_blob_off..group_blob_off + grp.len()].copy_from_slice(&grp);

    // --- COFF object ---
    const FILE_HDR: usize = 20;
    const SEC_HDR: usize = 40;
    let raw_ptr = align4(FILE_HDR + SEC_HDR);
    let raw_size = align4(sec.len());
    let reloc_ptr = raw_ptr + raw_size;
    let reloc_size = 10 * reloc_offsets.len();
    let sym_ptr = reloc_ptr + reloc_size;
    let sym_size = 18; // one symbol: section `.rsrc`
    let total_obj = sym_ptr + sym_size;

    let mut obj = vec![0u8; total_obj];
    // COFF file header
    obj[0..2].copy_from_slice(&0x8664u16.to_le_bytes()); // IMAGE_FILE_MACHINE_AMD64
    obj[2..4].copy_from_slice(&1u16.to_le_bytes()); // NumberOfSections
    obj[4..8].copy_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    obj[8..12].copy_from_slice(&(sym_ptr as u32).to_le_bytes()); // PointerToSymbolTable
    obj[12..16].copy_from_slice(&1u32.to_le_bytes()); // NumberOfSymbols
    obj[16..18].copy_from_slice(&0u16.to_le_bytes()); // SizeOfOptionalHeader
    obj[18..20].copy_from_slice(&0u16.to_le_bytes()); // Characteristics
    // Section header
    let sh = FILE_HDR;
    obj[sh..sh + 5].copy_from_slice(b".rsrc");
    obj[sh + 16..sh + 20].copy_from_slice(&(sec.len() as u32).to_le_bytes()); // SizeOfRawData
    obj[sh + 20..sh + 24].copy_from_slice(&(raw_ptr as u32).to_le_bytes()); // PointerToRawData
    obj[sh + 24..sh + 28].copy_from_slice(&(reloc_ptr as u32).to_le_bytes()); // PointerToRelocations
    obj[sh + 32..sh + 34].copy_from_slice(&(reloc_offsets.len() as u16).to_le_bytes()); // NumberOfRelocations
    // 0x40000040 | 0x00300000 = CNT_INITIALIZED_DATA | MEM_READ | ALIGN_4BYTES
    obj[sh + 36..sh + 40].copy_from_slice(&0x4030_0040u32.to_le_bytes());
    // Raw section data
    obj[raw_ptr..raw_ptr + sec.len()].copy_from_slice(&sec);
    // Relocations: IMAGE_REL_AMD64_ADDR32NB = 3, symbol index 0
    for (k, ro) in reloc_offsets.iter().enumerate() {
        let at = reloc_ptr + 10 * k;
        obj[at..at + 4].copy_from_slice(&ro.to_le_bytes());
        obj[at + 4..at + 8].copy_from_slice(&0u32.to_le_bytes());
        obj[at + 8..at + 10].copy_from_slice(&3u16.to_le_bytes());
    }
    // Symbol: name ".rsrc", Value=0, SectionNumber=1, Type=0, StorageClass=3 (STATIC)
    obj[sym_ptr..sym_ptr + 5].copy_from_slice(b".rsrc");
    obj[sym_ptr + 12..sym_ptr + 14].copy_from_slice(&1i16.to_le_bytes());
    obj[sym_ptr + 16] = 3;

    obj
}

fn main() {
    println!("cargo:rerun-if-changed=ym.ico");
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ico = manifest.join("ym.ico");
    if !ico.exists() {
        return;
    }
    let bytes = fs::read(&ico).expect("read ym.ico");
    let frames = parse_ico(&bytes);
    if frames.is_empty() {
        return;
    }
    let obj = rsrc_object(&frames);
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let obj_path = out_dir.join("ym_icon.o");
    fs::write(&obj_path, &obj).expect("write ym_icon.o");
    println!("cargo:rustc-link-arg={}", obj_path.display());
}
