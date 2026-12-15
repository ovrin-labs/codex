//! Pure-Rust ISO/IEC 18004 QR Code encoder (Byte mode, EC Level L, Versions 1–10)
//! and Unicode half-block terminal renderer (`█`, `▀`, `▄`, ` `).
//!
//! Zero external crates or runtime binaries required. Supports payloads up to 271 bytes,
//! covering outbound HTTPS relay / tunnel / LAN URLs with fragment auth tokens.

use ratatui::style::Color;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::text::Span;

struct VersionSpec {
    version: u8,
    ec_per_block: usize,
    g1_blocks: usize,
    g1_data: usize,
    g2_blocks: usize,
    g2_data: usize,
    alignment: &'static [usize],
}

impl VersionSpec {
    const fn size(&self) -> usize {
        17 + 4 * (self.version as usize)
    }

    const fn total_data_codewords(&self) -> usize {
        self.g1_blocks * self.g1_data + self.g2_blocks * self.g2_data
    }

    const fn byte_count_bits(&self) -> usize {
        if self.version <= 9 { 8 } else { 16 }
    }

    const fn max_byte_payload(&self) -> usize {
        // 4 bits mode indicator + count bits + 8 * len <= total_data_codewords * 8
        (self.total_data_codewords() * 8 - 4 - self.byte_count_bits()) / 8
    }
}

// ISO/IEC 18004 Table 9 — Error Correction Level L, Versions 1..=10.
const VERSION_SPECS: [VersionSpec; 10] = [
    VersionSpec { version: 1, ec_per_block: 7, g1_blocks: 1, g1_data: 19, g2_blocks: 0, g2_data: 0, alignment: &[] },
    VersionSpec { version: 2, ec_per_block: 10, g1_blocks: 1, g1_data: 34, g2_blocks: 0, g2_data: 0, alignment: &[6, 18] },
    VersionSpec { version: 3, ec_per_block: 15, g1_blocks: 1, g1_data: 55, g2_blocks: 0, g2_data: 0, alignment: &[6, 22] },
    VersionSpec { version: 4, ec_per_block: 20, g1_blocks: 1, g1_data: 80, g2_blocks: 0, g2_data: 0, alignment: &[6, 26] },
    VersionSpec { version: 5, ec_per_block: 26, g1_blocks: 1, g1_data: 108, g2_blocks: 0, g2_data: 0, alignment: &[6, 30] },
    VersionSpec { version: 6, ec_per_block: 18, g1_blocks: 2, g1_data: 68, g2_blocks: 0, g2_data: 0, alignment: &[6, 34] },
    VersionSpec { version: 7, ec_per_block: 20, g1_blocks: 2, g1_data: 78, g2_blocks: 0, g2_data: 0, alignment: &[6, 22, 38] },
    VersionSpec { version: 8, ec_per_block: 24, g1_blocks: 2, g1_data: 97, g2_blocks: 0, g2_data: 0, alignment: &[6, 24, 42] },
    VersionSpec { version: 9, ec_per_block: 30, g1_blocks: 2, g1_data: 116, g2_blocks: 0, g2_data: 0, alignment: &[6, 26, 46] },
    VersionSpec { version: 10, ec_per_block: 18, g1_blocks: 2, g1_data: 68, g2_blocks: 2, g2_data: 69, alignment: &[6, 28, 50] },
];

#[derive(Clone, Debug)]
pub struct QrMatrix {
    pub size: usize,
    modules: Vec<bool>,
}

impl QrMatrix {
    pub fn encode(text: &str) -> Result<Self, String> {
        let data = text.as_bytes();
        let spec = VERSION_SPECS
            .iter()
            .find(|spec| data.len() <= spec.max_byte_payload())
            .ok_or_else(|| format!("QR payload too long ({} bytes, max 271)", data.len()))?;

        let data_codewords = encode_byte_mode(data, spec);
        let interleaved = add_ecc_and_interleave(&data_codewords, spec);

        let size = spec.size();
        let mut base = vec![false; size * size];
        let mut is_function = vec![false; size * size];

        draw_function_patterns(&mut base, &mut is_function, spec);
        draw_codewords(&mut base, &is_function, size, &interleaved);

        let mut best_modules = Vec::new();
        let mut best_penalty = u32::MAX;
        for mask in 0u8..8 {
            let mut candidate = base.clone();
            apply_mask(&mut candidate, &is_function, size, mask);
            draw_format_bits(&mut candidate, size, mask);
            if spec.version >= 7 {
                draw_version_bits(&mut candidate, size, spec.version);
            }
            let penalty = penalty_score(&candidate, size);
            if penalty < best_penalty {
                best_penalty = penalty;
                best_modules = candidate;
            }
        }

        Ok(Self {
            size,
            modules: best_modules,
        })
    }

    #[inline]
    pub fn get(&self, x: isize, y: isize) -> bool {
        if x < 0 || y < 0 {
            return false;
        }
        let (ux, uy) = (x as usize, y as usize);
        if ux >= self.size || uy >= self.size {
            return false;
        }
        self.modules[uy * self.size + ux]
    }

    /// Render the QR code as crisp high-contrast `ratatui` lines using Unicode half-blocks
    /// (`█`, `▀`, `▄`, ` `) with a 2-module white quiet zone for reliable phone scanning.
    pub fn to_ratatui_lines(&self, indent: &str) -> Vec<Line<'static>> {
        let quiet: isize = 4;
        let total = self.size as isize + quiet * 2;
        let style = Style::default().fg(Color::Black).bg(Color::White);
        let mut lines = Vec::new();

        let mut y = -quiet;
        while y < self.size as isize + quiet {
            let mut row = String::with_capacity(total as usize);
            for x in -quiet..(self.size as isize + quiet) {
                let top = self.get(x, y);
                let bottom = if y + 1 < self.size as isize + quiet {
                    self.get(x, y + 1)
                } else {
                    false
                };
                let glyph = match (top, bottom) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                };
                row.push(glyph);
            }
            lines.push(Line::from(vec![
                Span::raw(indent.to_string()),
                Span::styled(row, style),
            ]));
            y += 2;
        }

        lines
    }

    /// Render the QR code as plain ANSI escaped text (black modules on white quiet zone).
    pub fn to_ansi_string(&self, indent: &str) -> String {
        let quiet: isize = 2;
        let mut out = String::new();
        let mut y = -quiet;
        while y < self.size as isize + quiet {
            out.push_str(indent);
            out.push_str("\x1b[30;107m");
            for x in -quiet..(self.size as isize + quiet) {
                let top = self.get(x, y);
                let bottom = if y + 1 < self.size as isize + quiet {
                    self.get(x, y + 1)
                } else {
                    false
                };
                let glyph = match (top, bottom) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                };
                out.push(glyph);
            }
            out.push_str("\x1b[0m\n");
            y += 2;
        }
        out
    }
}

fn push_bits(bits: &mut Vec<u8>, value: u32, len: usize) {
    for i in (0..len).rev() {
        bits.push(((value >> i) & 1) as u8);
    }
}

fn encode_byte_mode(data: &[u8], spec: &VersionSpec) -> Vec<u8> {
    let capacity_bits = spec.total_data_codewords() * 8;
    let mut bits = Vec::with_capacity(capacity_bits);
    // Mode indicator: Byte = 0100
    push_bits(&mut bits, 0b0100, 4);
    push_bits(&mut bits, data.len() as u32, spec.byte_count_bits());
    for &byte in data {
        push_bits(&mut bits, u32::from(byte), 8);
    }
    // Terminator (up to 4 zero bits)
    let terminator = (capacity_bits - bits.len()).min(4);
    push_bits(&mut bits, 0, terminator);
    // Byte alignment padding
    while !bits.len().is_multiple_of(8) {
        bits.push(0);
    }
    let mut codewords = Vec::with_capacity(spec.total_data_codewords());
    for chunk in bits.chunks_exact(8) {
        let mut byte = 0u8;
        for &bit in chunk {
            byte = (byte << 1) | bit;
        }
        codewords.push(byte);
    }
    // Alternate pad codewords 0xEC and 0x11
    let mut pad_idx = 0usize;
    while codewords.len() < spec.total_data_codewords() {
        codewords.push(if pad_idx.is_multiple_of(2) { 0xEC } else { 0x11 });
        pad_idx += 1;
    }
    codewords
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut res = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            res ^= a;
        }
        let hi = (a & 0x80) != 0;
        a <<= 1;
        if hi {
            a ^= 0x1D; // Primitive polynomial x^8 + x^4 + x^3 + x^2 + 1 (0x11D)
        }
        b >>= 1;
    }
    res
}

fn rs_generator(degree: usize) -> Vec<u8> {
    let mut poly = vec![0u8; degree];
    poly[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for j in 0..degree {
            poly[j] = gf_mul(poly[j], root);
            if j + 1 < degree {
                poly[j] ^= poly[j + 1];
            }
        }
        root = gf_mul(root, 0x02);
    }
    poly
}

fn rs_remainder(data: &[u8], generator: &[u8]) -> Vec<u8> {
    let degree = generator.len();
    let mut rem = vec![0u8; degree];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.rotate_left(1);
        rem[degree - 1] = 0;
        for (slot, &coeff) in rem.iter_mut().zip(generator.iter()) {
            *slot ^= gf_mul(coeff, factor);
        }
    }
    rem
}

fn add_ecc_and_interleave(data: &[u8], spec: &VersionSpec) -> Vec<u8> {
    let generator = rs_generator(spec.ec_per_block);
    let mut data_blocks: Vec<&[u8]> = Vec::with_capacity(spec.g1_blocks + spec.g2_blocks);
    let mut ecc_blocks: Vec<Vec<u8>> = Vec::with_capacity(spec.g1_blocks + spec.g2_blocks);

    let mut offset = 0;
    for _ in 0..spec.g1_blocks {
        let slice = &data[offset..offset + spec.g1_data];
        offset += spec.g1_data;
        ecc_blocks.push(rs_remainder(slice, &generator));
        data_blocks.push(slice);
    }
    for _ in 0..spec.g2_blocks {
        let slice = &data[offset..offset + spec.g2_data];
        offset += spec.g2_data;
        ecc_blocks.push(rs_remainder(slice, &generator));
        data_blocks.push(slice);
    }

    let max_data_len = spec.g1_data.max(spec.g2_data);
    let mut result = Vec::with_capacity(
        spec.total_data_codewords() + (spec.g1_blocks + spec.g2_blocks) * spec.ec_per_block,
    );
    for i in 0..max_data_len {
        for block in &data_blocks {
            if let Some(&b) = block.get(i) {
                result.push(b);
            }
        }
    }
    for i in 0..spec.ec_per_block {
        for block in &ecc_blocks {
            result.push(block[i]);
        }
    }
    result
}

fn set_function(
    modules: &mut [bool],
    is_function: &mut [bool],
    size: usize,
    x: usize,
    y: usize,
    dark: bool,
) {
    let idx = y * size + x;
    modules[idx] = dark;
    is_function[idx] = true;
}

fn draw_finder(modules: &mut [bool], is_function: &mut [bool], size: usize, cx: isize, cy: isize) {
    for dy in -4..=4 {
        for dx in -4..=4 {
            let x = cx + dx;
            let y = cy + dy;
            if x < 0 || y < 0 || x >= size as isize || y >= size as isize {
                continue;
            }
            let dist = dx.abs().max(dy.abs());
            let dark = dist != 2 && dist != 4;
            set_function(modules, is_function, size, x as usize, y as usize, dark);
        }
    }
}

fn draw_alignment(modules: &mut [bool], is_function: &mut [bool], size: usize, cx: usize, cy: usize) {
    for dy in -2isize..=2 {
        for dx in -2isize..=2 {
            let x = (cx as isize + dx) as usize;
            let y = (cy as isize + dy) as usize;
            let dist = dx.abs().max(dy.abs());
            let dark = dist != 1;
            set_function(modules, is_function, size, x, y, dark);
        }
    }
}

fn draw_function_patterns(modules: &mut [bool], is_function: &mut [bool], spec: &VersionSpec) {
    let size = spec.size();
    // Timing patterns
    for i in 0..size {
        let dark = i.is_multiple_of(2);
        set_function(modules, is_function, size, 6, i, dark);
        set_function(modules, is_function, size, i, 6, dark);
    }
    // 3 finder patterns + separators
    draw_finder(modules, is_function, size, 3, 3);
    draw_finder(modules, is_function, size, (size - 4) as isize, 3);
    draw_finder(modules, is_function, size, 3, (size - 4) as isize);

    // Alignment patterns (skipping corners overlapping finder patterns)
    let coords = spec.alignment;
    for (iy, &cy) in coords.iter().enumerate() {
        for (ix, &cx) in coords.iter().enumerate() {
            let overlaps_finder = (ix == 0 && iy == 0)
                || (ix == 0 && iy == coords.len() - 1)
                || (ix == coords.len() - 1 && iy == 0);
            if !overlaps_finder {
                draw_alignment(modules, is_function, size, cx, cy);
            }
        }
    }

    // Reserve format info strips + fixed dark module
    for i in 0..=8 {
        if i != 6 {
            set_function(modules, is_function, size, 8, i, false);
            set_function(modules, is_function, size, i, 8, false);
        }
    }
    for i in 0..8 {
        set_function(modules, is_function, size, size - 1 - i, 8, false);
        set_function(modules, is_function, size, 8, size - 1 - i, false);
    }
    set_function(modules, is_function, size, 8, size - 8, true);

    // Reserve version info areas for versions >= 7
    if spec.version >= 7 {
        for i in 0..6 {
            for j in 0..3 {
                set_function(modules, is_function, size, size - 11 + j, i, false);
                set_function(modules, is_function, size, i, size - 11 + j, false);
            }
        }
    }
}

fn draw_codewords(modules: &mut [bool], is_function: &[bool], size: usize, data: &[u8]) {
    let mut bit_idx = 0usize;
    let total_bits = data.len() * 8;
    let mut right = (size as isize) - 1;
    let mut upward = true;

    while right >= 1 {
        if right == 6 {
            right = 5;
        }
        for step in 0..size {
            let y = if upward { size - 1 - step } else { step };
            for dx in 0..2 {
                let x = (right - dx) as usize;
                let idx = y * size + x;
                if !is_function[idx] {
                    let dark = if bit_idx < total_bits {
                        ((data[bit_idx >> 3] >> (7 - (bit_idx & 7))) & 1) != 0
                    } else {
                        false
                    };
                    modules[idx] = dark;
                    bit_idx += 1;
                }
            }
        }
        upward = !upward;
        right -= 2;
    }
}

fn apply_mask(modules: &mut [bool], is_function: &[bool], size: usize, mask: u8) {
    for y in 0..size {
        for x in 0..size {
            let idx = y * size + x;
            if is_function[idx] {
                continue;
            }
            let invert = match mask {
                0 => (x + y).is_multiple_of(2),
                1 => y.is_multiple_of(2),
                2 => x.is_multiple_of(3),
                3 => (x + y).is_multiple_of(3),
                4 => (y / 2 + x / 3).is_multiple_of(2),
                5 => ((x * y) % 2 + (x * y) % 3) == 0,
                6 => (((x * y) % 2 + (x * y) % 3) % 2) == 0,
                7 => (((x + y) % 2 + (x * y) % 3) % 2) == 0,
                _ => false,
            };
            if invert {
                modules[idx] = !modules[idx];
            }
        }
    }
}

fn draw_format_bits(modules: &mut [bool], size: usize, mask: u8) {
    // EC Level L = 0b01
    let data = (0b01u32 << 3) | u32::from(mask & 7);
    let mut rem = data;
    for _ in 0..10 {
        rem = (rem << 1) ^ (((rem >> 9) & 1) * 0x537);
    }
    let bits = ((data << 10) | rem) ^ 0x5412;

    // First copy around top-left finder
    for i in 0..=5 {
        modules[i * size + 8] = ((bits >> i) & 1) != 0;
    }
    modules[7 * size + 8] = ((bits >> 6) & 1) != 0;
    modules[8 * size + 8] = ((bits >> 7) & 1) != 0;
    modules[8 * size + 7] = ((bits >> 8) & 1) != 0;
    for i in 9..15 {
        modules[8 * size + (14 - i)] = ((bits >> i) & 1) != 0;
    }

    // Second copy along top-right & bottom-left
    for i in 0..8 {
        modules[8 * size + (size - 1 - i)] = ((bits >> i) & 1) != 0;
    }
    for i in 8..15 {
        modules[(size - 15 + i) * size + 8] = ((bits >> i) & 1) != 0;
    }
    modules[(size - 8) * size + 8] = true;
}

fn draw_version_bits(modules: &mut [bool], size: usize, version: u8) {
    let mut rem = u32::from(version);
    for _ in 0..12 {
        rem = (rem << 1) ^ (((rem >> 11) & 1) * 0x1F25);
    }
    let bits = (u32::from(version) << 12) | rem;
    for i in 0..18 {
        let dark = ((bits >> i) & 1) != 0;
        let a = size - 11 + (i % 3);
        let b = i / 3;
        modules[b * size + a] = dark;
        modules[a * size + b] = dark;
    }
}

fn penalty_score(modules: &[bool], size: usize) -> u32 {
    let mut penalty = 0u32;

    // Rule 1: Adjacent runs of >= 5 same-color modules (rows and columns)
    for y in 0..size {
        let mut run_color = modules[y * size];
        let mut run_len = 1u32;
        for x in 1..size {
            let color = modules[y * size + x];
            if color == run_color {
                run_len += 1;
                if run_len == 5 {
                    penalty += 3;
                } else if run_len > 5 {
                    penalty += 1;
                }
            } else {
                run_color = color;
                run_len = 1;
            }
        }
    }
    for x in 0..size {
        let mut run_color = modules[x];
        let mut run_len = 1u32;
        for y in 1..size {
            let color = modules[y * size + x];
            if color == run_color {
                run_len += 1;
                if run_len == 5 {
                    penalty += 3;
                } else if run_len > 5 {
                    penalty += 1;
                }
            } else {
                run_color = color;
                run_len = 1;
            }
        }
    }

    // Rule 2: 2x2 uniform blocks
    for y in 0..(size - 1) {
        for x in 0..(size - 1) {
            let c = modules[y * size + x];
            if c == modules[y * size + x + 1]
                && c == modules[(y + 1) * size + x]
                && c == modules[(y + 1) * size + x + 1]
            {
                penalty += 3;
            }
        }
    }

    // Rule 4: Dark/light module balance
    let dark_count = modules.iter().filter(|&&m| m).count();
    let total = size * size;
    let percent = (dark_count * 100) / total;
    let deviation = percent.abs_diff(50) / 5;
    penalty += (deviation as u32) * 10;

    penalty
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn encodes_short_and_token_urls() {
        let short = QrMatrix::encode("https://example.com").expect("short QR");
        assert_eq!(short.size, 25); // Version 2 for 19-byte URL + mode/count

        let url = "http://codex-host.local:41923/#token=abcdefghijklmnopqrstuvwxyz0123456789ABCDEF";
        let qr = QrMatrix::encode(url).expect("token URL QR");
        assert!(qr.size >= 33 && qr.size <= 57);
        // Finder pattern top-left outer ring & center dot must be dark
        assert!(qr.get(0, 0));
        assert!(qr.get(3, 3));
        assert!(!qr.get(1, 1));
        assert!(!qr.get(7, 7));

        let lines = qr.to_ratatui_lines("  ");
        assert!(!lines.is_empty());
    }
}
