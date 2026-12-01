//! Byte sequences with a fixed meaning, marked in the hex Bytes view.

use std::ops::Range;

use super::hex_select::{CopyFormat, selection_text};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recognized {
    pub bytes: Range<usize>,
    pub name: &'static str,
}

// UTF-32 LE before UTF-16 LE: FF FE 00 00 starts with FF FE.
const SIGNATURES: [(&[u8], &str); 18] = [
    (b"\xEF\xBB\xBF", "UTF-8 BOM"),
    (b"\xFF\xFE\0\0", "UTF-32 LE BOM"),
    (b"\0\0\xFE\xFF", "UTF-32 BE BOM"),
    (b"\xFF\xFE", "UTF-16 LE BOM"),
    (b"\xFE\xFF", "UTF-16 BE BOM"),
    (b"\x89PNG\r\n\x1A\n", "PNG signature"),
    (b"GIF87a", "GIF signature"),
    (b"GIF89a", "GIF signature"),
    (b"\xFF\xD8\xFF", "JPEG start of image"),
    (b"PK\x03\x04", "ZIP local file header"),
    (b"\x7FELF", "ELF magic"),
    (b"%PDF-", "PDF header"),
    (b"\x1F\x8B\x08", "gzip deflate header"),
    (b"\xC1\x83\x2A\x9E", "Unreal package tag"),
    (b"DDS ", "DDS magic"),
    (b"RIFF", "RIFF header"),
    (b"OggS", "Ogg capture pattern"),
    (b"fLaC", "FLAC stream marker"),
];

const CR_LF: &[u8] = b"\r\n";

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

fn pe_signature(bytes: &[u8]) -> Option<Range<usize>> {
    if !bytes.starts_with(b"MZ") {
        return None;
    }
    let pointer = u32::from_le_bytes(bytes.get(0x3C..0x40)?.try_into().ok()?) as usize;
    let signature = pointer..pointer.checked_add(4)?;
    (bytes.get(signature.clone())? == b"PE\0\0").then_some(signature)
}

fn file_signatures(bytes: &[u8]) -> Vec<Recognized> {
    if let Some(&(magic, name)) = SIGNATURES.iter().find(|(magic, _)| bytes.starts_with(magic)) {
        return vec![Recognized {
            bytes: 0..magic.len(),
            name,
        }];
    }
    let Some(pe) = pe_signature(bytes) else {
        return Vec::new();
    };
    vec![
        Recognized {
            bytes: 0..2,
            name: "DOS MZ header",
        },
        Recognized {
            bytes: pe,
            name: "PE signature",
        },
    ]
}

/// Sequences with a byte in `window`. They never overlap, so a byte has at most one name.
pub fn recognized_in(bytes: &[u8], window: Range<usize>) -> Vec<Recognized> {
    let mut found = file_signatures(bytes);
    for start in window.start.saturating_sub(1)..window.end {
        let pair = start..start + CR_LF.len();
        if bytes.get(pair.clone()) == Some(CR_LF)
            && !found.iter().any(|r| overlaps(&r.bytes, &pair))
        {
            found.push(Recognized {
                bytes: pair,
                name: "CR LF",
            });
        }
    }
    found.retain(|r| overlaps(&r.bytes, &window));
    found
}

pub fn describe(found: &[Recognized], bytes: &[u8], offset: usize) -> Option<String> {
    let recognized = found.iter().find(|r| r.bytes.contains(&offset))?;
    let hex = selection_text(bytes, std::slice::from_ref(&recognized.bytes), CopyFormat::Hex)?;
    Some(format!("{} ({hex})", recognized.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(bytes: &[u8], window: Range<usize>) -> Vec<(Range<usize>, &'static str)> {
        recognized_in(bytes, window)
            .into_iter()
            .map(|r| (r.bytes, r.name))
            .collect()
    }

    const SIGNED: [(&[u8], &str); 18] = [
        (b"\xEF\xBB\xBFtext", "UTF-8 BOM"),
        (b"\xFF\xFE\0\0t\0\0\0", "UTF-32 LE BOM"),
        (b"\0\0\xFE\xFF\0\0\0t", "UTF-32 BE BOM"),
        (b"\xFF\xFEt\0", "UTF-16 LE BOM"),
        (b"\xFE\xFF\0t", "UTF-16 BE BOM"),
        (b"\x89PNG\r\n\x1A\n\0\0\0\x0DIHDR", "PNG signature"),
        (b"GIF87a\x01\0", "GIF signature"),
        (b"GIF89a\x01\0", "GIF signature"),
        (b"\xFF\xD8\xFF\xE0\0\x10JFIF", "JPEG start of image"),
        (b"PK\x03\x04\x14\0", "ZIP local file header"),
        (b"\x7FELF\x02\x01", "ELF magic"),
        (b"%PDF-1.7\n", "PDF header"),
        (b"\x1F\x8B\x08\0", "gzip deflate header"),
        (b"\xC1\x83\x2A\x9E\xF9\xFF", "Unreal package tag"),
        (b"DDS \x7C\0\0\0", "DDS magic"),
        (b"RIFF\x24\0\0\0WAVE", "RIFF header"),
        (b"OggS\0\x02", "Ogg capture pattern"),
        (b"fLaC\0\0\0\x22", "FLAC stream marker"),
    ];

    fn signature_len(name: &str) -> usize {
        match name {
            "UTF-16 LE BOM" | "UTF-16 BE BOM" => 2,
            "UTF-8 BOM" | "JPEG start of image" | "gzip deflate header" => 3,
            "PDF header" => 5,
            "GIF signature" => 6,
            "PNG signature" => 8,
            _ => 4,
        }
    }

    #[test]
    fn each_signature_is_recognized_at_offset_0() {
        for (bytes, name) in SIGNED {
            assert_eq!(found(bytes, 0..16), [(0..signature_len(name), name)], "{name}");
        }
    }

    #[test]
    fn a_signature_after_offset_0_is_not_recognized() {
        for (bytes, name) in SIGNED {
            let shifted = [&b" "[..], bytes].concat();
            let names: Vec<_> = found(&shifted, 0..16).into_iter().map(|(_, n)| n).collect();
            assert!(!names.contains(&name), "{name}: {names:?}");
        }
    }

    #[test]
    fn a_utf32_le_bom_wins_over_the_utf16_le_bom_it_starts_with() {
        assert_eq!(found(b"\xFF\xFE\0\0", 0..16), [(0..4, "UTF-32 LE BOM")]);
        assert_eq!(found(b"\xFF\xFEA\0", 0..16), [(0..2, "UTF-16 LE BOM")]);
    }

    #[test]
    fn every_crlf_pair_is_marked_but_a_lone_cr_or_lf_is_not() {
        assert_eq!(
            found(b"a\r\nb\rc\nd\r\n\r\n\n\r", 0..16),
            [(1..3, "CR LF"), (8..10, "CR LF"), (10..12, "CR LF")]
        );
    }

    #[test]
    fn the_crlf_inside_the_png_signature_is_only_part_of_the_signature() {
        assert_eq!(found(b"\x89PNG\r\n\x1A\n", 0..16), [(0..8, "PNG signature")]);
    }

    #[test]
    fn a_crlf_split_across_two_rows_is_found_from_both() {
        let bytes = [&[b'a'; 15][..], &b"\r\nb"[..]].concat();
        assert_eq!(found(&bytes, 0..16), [(15..17, "CR LF")]);
        assert_eq!(found(&bytes, 16..32), [(15..17, "CR LF")]);
    }

    #[test]
    fn a_row_gets_only_the_sequences_that_overlap_it() {
        let mut bytes = b"\x89PNG\r\n\x1A\n".to_vec();
        bytes.resize(40, 0);
        bytes.extend_from_slice(b"\r\n");
        assert_eq!(found(&bytes, 0..16), [(0..8, "PNG signature")]);
        assert_eq!(found(&bytes, 16..32), []);
        assert_eq!(found(&bytes, 32..48), [(40..42, "CR LF")]);
    }

    #[test]
    fn truncated_sequences_and_rows_past_the_end_are_not_recognized() {
        assert_eq!(found(b"\x89PNG\r\n\x1A", 0..16), [(4..6, "CR LF")]);
        assert_eq!(found(b"%PDF", 0..16), []);
        assert_eq!(found(b"\xEF\xBB", 0..16), []);
        assert_eq!(found(b"ab\r", 0..16), []);
        assert_eq!(found(b"", 0..16), []);
        assert_eq!(found(b"a\r\n", 16..32), []);
    }

    fn pe_file(pointer: u32, signature_at: usize) -> Vec<u8> {
        let mut bytes = vec![0; 0x80];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3C..0x40].copy_from_slice(&pointer.to_le_bytes());
        bytes[signature_at..signature_at + 4].copy_from_slice(b"PE\0\0");
        bytes
    }

    #[test]
    fn mz_is_marked_with_the_pe_signature_its_header_points_at() {
        let bytes = pe_file(0x48, 0x48);
        assert_eq!(found(&bytes, 0..16), [(0..2, "DOS MZ header")]);
        assert_eq!(found(&bytes, 0x40..0x50), [(0x48..0x4C, "PE signature")]);
    }

    #[test]
    fn mz_without_a_pe_signature_where_it_points_is_not_marked() {
        assert_eq!(found(&pe_file(0x50, 0x48), 0..16), []);
        assert_eq!(found(&pe_file(0x48, 0x48), 0x50..0x60), []);
        assert_eq!(found(&pe_file(u32::MAX, 0x48), 0..16), []);
        assert_eq!(found(&pe_file(0x7E, 0x48), 0..16), []);
        assert_eq!(found(b"MZ\x90\0", 0..16), []);
    }

    #[test]
    fn describe_names_the_sequence_under_a_byte_and_its_bytes() {
        let bytes = b"x\r\nyz";
        let found = recognized_in(bytes, 0..16);
        assert_eq!(describe(&found, bytes, 0), None);
        assert_eq!(describe(&found, bytes, 1).as_deref(), Some("CR LF (0D 0A)"));
        assert_eq!(describe(&found, bytes, 2).as_deref(), Some("CR LF (0D 0A)"));
        assert_eq!(describe(&found, bytes, 3), None);
    }
}
