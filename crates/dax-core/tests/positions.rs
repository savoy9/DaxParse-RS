use dax_core::{LineIndex, TextSpan, Utf16Mapper};

#[test]
fn owned_index_keeps_the_original_buffer() {
    let source = String::from("😀\nx");
    let ptr = source.as_ptr();
    let index = LineIndex::from_string(source);
    assert_eq!(index.source().as_ptr(), ptr);
    assert_eq!(index.position(5), Some((2, 1)));
    let source = index.into_source();
    assert_eq!(source.as_ptr(), ptr);
}

#[test]
fn every_scalar_boundary_round_trips_but_no_partial_character_does() {
    let alphabet = [
        "", "ab", "é", "語", "🎉", "\r", "\n", "\u{85}", "\u{2028}", "\u{2029}",
    ];
    for a in alphabet {
        for b in alphabet {
            let source = format!("{a}{b}");
            let mapper = Utf16Mapper::new(&source);
            let lines = LineIndex::new(&source);
            for byte in 0..=source.len() + 1 {
                let expected = source.get(..byte).map(|s| s.encode_utf16().count() as u32);
                assert_eq!(mapper.byte_to_utf16(byte as u32), expected);
                if let Some(unit) = expected {
                    assert_eq!(mapper.utf16_to_byte(unit), Some(byte as u32));
                    let (line, col) = lines.position(byte as u32).unwrap();
                    assert_eq!(lines.byte_offset(line, col), Some(byte as u32));
                }
            }
            let units = source.encode_utf16().collect::<Vec<_>>();
            for i in 0..=units.len() {
                let expected = String::from_utf16(&units[..i]).ok().map(|s| s.len() as u32);
                assert_eq!(mapper.utf16_to_byte(i as u32), expected);
            }
            assert_eq!(mapper.utf16_to_byte(u32::MAX), None);
        }
    }
}

#[test]
fn word_boundaries_preserve_crlf_unicode_and_adjacent_control_bytes() {
    for pad in 0..16 {
        let source = format!(
            "{}\r\n\u{b}\n\u{b}é🎉\u{2028}abcd\r\u{c}abcdefghi",
            "x".repeat(pad)
        );
        let index = LineIndex::new(&source);
        let mapper = Utf16Mapper::new(&source);
        for i in 0..=source.len() {
            let expected = source.get(..i).map(|s| s.encode_utf16().count() as u32);
            assert_eq!(mapper.byte_to_utf16(i as u32), expected);
            assert_eq!(index.mapper().byte_to_utf16(i as u32), expected);
            if let Some(unit) = expected {
                assert_eq!(index.mapper().utf16_to_byte(unit), Some(i as u32));
            }
        }
        for (line, offset) in [(2, 2), (3, 4), (4, 14), (5, 19)] {
            assert_eq!(index.byte_offset(line, 1), Some((pad + offset) as u32));
        }
    }
}

#[test]
fn ascii_span_mapping_checks_eof_and_overflow() {
    let mapper = Utf16Mapper::new("01234567");
    for (start, length, expected) in [
        (8, 0, Some((8, 0))),
        (0, 8, Some((0, 8))),
        (7, 2, None),
        (1, u32::MAX, None),
    ] {
        assert_eq!(mapper.span_to_utf16(TextSpan { start, length }), expected);
    }
}

#[test]
fn columns_are_one_based_utf16_and_crlf_is_one_break() {
    let source = "é🎉\r\nA\u{85}B\u{2028}C\u{2029}\rD\n";
    let index = LineIndex::new(source);
    assert_eq!(index.position(6), Some((1, 4)));
    assert_eq!(index.position(7), Some((1, 5)));
    assert_eq!(index.position(8), Some((2, 1)));
    assert_eq!(index.position(source.len() as u32), Some((7, 1)));
    assert_eq!(index.byte_offset(1, 3), None);
    assert_eq!(index.byte_offset(1, 6), None);
    assert_eq!(index.byte_offset(0, 1), None);
    assert_eq!(index.byte_offset(2, 0), None);
    assert_eq!(index.byte_offset(8, 1), None);
    let mapper = index.mapper();
    assert_eq!(
        mapper.span_to_utf16(TextSpan {
            start: 2,
            length: 4
        }),
        Some((1, 2))
    );
    assert_eq!(
        mapper.span_to_utf16(TextSpan {
            start: 2,
            length: u32::MAX
        }),
        None
    );
}
