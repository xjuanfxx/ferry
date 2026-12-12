// Included by build.rs (Ferry and the installer): assets/ferry.res (icon,
// manifest, version; made by tools/make_icon.py) with its version block
// rebuilt from Cargo.toml, so Explorer's Properties always say the version
// being built.

/// Copies `src` to `dst`, putting in a version block for `version`.
fn versioned_res(src: &std::path::Path, dst: &std::path::Path, version: &str, file: &str, description: &str) {
    let data = std::fs::read(src).expect("assets/ferry.res");
    let mut out = Vec::new();
    let mut i = 0;
    while i + 8 <= data.len() {
        let size = u32::from_le_bytes(data[i..i + 4].try_into().unwrap()) as usize;
        let head = u32::from_le_bytes(data[i + 4..i + 8].try_into().unwrap()) as usize;
        let end = i + head + size;
        let end_pad = end + (4 - end % 4) % 4;
        // Type and name as numbers (0xFFFF, id): RT_VERSION is 16.
        let ty = u16::from_le_bytes(data[i + 10..i + 12].try_into().unwrap());
        let is_num = u16::from_le_bytes(data[i + 8..i + 10].try_into().unwrap()) == 0xFFFF;
        if is_num && ty == 16 {
            let vi = version_info(version, file, description);
            let mut h = data[i..i + head].to_vec();
            h[0..4].copy_from_slice(&(vi.len() as u32).to_le_bytes());
            out.extend_from_slice(&h);
            out.extend_from_slice(&vi);
            while out.len() % 4 != 0 {
                out.push(0);
            }
        } else {
            out.extend_from_slice(&data[i..end_pad.min(data.len())]);
        }
        i = end_pad;
    }
    std::fs::write(dst, out).unwrap();
}

fn pad4(mut v: Vec<u8>) -> Vec<u8> {
    while v.len() % 4 != 0 {
        v.push(0);
    }
    v
}

fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16().chain(std::iter::once(0)).flat_map(|c| c.to_le_bytes()).collect()
}

/// One VS_VERSIONINFO-style block: length, value length, type, key, value, children.
fn block(key: &str, value: &[u8], wtype: u16, value_len: u16, children: &[u8]) -> Vec<u8> {
    let mut head = vec![0, 0];
    head.extend_from_slice(&value_len.to_le_bytes());
    head.extend_from_slice(&wtype.to_le_bytes());
    head.extend(utf16z(key));
    let mut out = pad4(head);
    out.extend_from_slice(value);
    if !children.is_empty() {
        out = pad4(out);
        out.extend_from_slice(children);
    }
    let len = out.len() as u16;
    out[0..2].copy_from_slice(&len.to_le_bytes());
    out
}

fn version_info(version: &str, file: &str, description: &str) -> Vec<u8> {
    let mut n: Vec<u32> = version.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).take(4).map(|s| s.parse().unwrap_or(0)).collect();
    n.resize(4, 0);
    // "0.1.7+1" shows as 0.1.7.1, like Ferry itself says it.
    let text = version.replace('+', ".");
    let string = |k: &str, v: &str| {
        let val = utf16z(v);
        pad4(block(k, &val, 1, (val.len() / 2) as u16, &[]))
    };
    let mut strings = Vec::new();
    for (k, v) in [
        ("CompanyName", "Ferry"),
        ("FileDescription", description),
        ("FileVersion", text.as_str()),
        ("InternalName", file.trim_end_matches(".exe")),
        ("LegalCopyright", "Ferry contributors"),
        ("OriginalFilename", file),
        ("ProductName", "Ferry"),
        ("ProductVersion", text.as_str()),
    ] {
        strings.extend(string(k, v));
    }
    let table = pad4(block("040904B0", &[], 1, 0, &strings));
    let sfi = pad4(block("StringFileInfo", &[], 1, 0, &table));
    let tr: Vec<u8> = [0x0409u16, 0x04B0].iter().flat_map(|x| x.to_le_bytes()).collect();
    let vfi = pad4(block("VarFileInfo", &[], 1, 0, &block("Translation", &tr, 0, 4, &[])));
    let (ms, ls) = ((n[0] << 16) | n[1], (n[2] << 16) | n[3]);
    let fixed: Vec<u8> = [0xFEEF04BDu32, 0x00010000, ms, ls, ms, ls, 0x3F, 0, 0x40004, 1, 0, 0, 0].iter().flat_map(|x| x.to_le_bytes()).collect();
    let mut children = sfi;
    children.extend(vfi);
    block("VS_VERSION_INFO", &fixed, 0, fixed.len() as u16, &children)
}
