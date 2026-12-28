use zunder_term::sanitize;

#[test]
fn foreign_fields_are_single_line_before_trusted_styling() {
    let foreign = "Café 👩‍💻 東京\x1b[2J\x1b]8;;url\x07link\x1b]8;;\x1b\\\r\n\t\x7f\u{9b}A\x1b[";
    let safe = sanitize(foreign);
    let expected =
        r"Café 👩‍💻 東京\u{1b}[2J\u{1b}]8;;url\u{7}link\u{1b}]8;;\u{1b}\\r\n\t\u{7f}\u{9b}A\u{1b}[";
    assert_eq!(safe, expected);
    assert_eq!(
        format!("\x1b[31m{safe}\x1b[0m"),
        format!("\x1b[31m{expected}\x1b[0m")
    );
}

#[test]
fn controls_and_unicode_direction_and_line_changes_are_visible() {
    for code in (0..=31)
        .chain(127..=159)
        .chain([0x61c, 0x200e, 0x200f])
        .chain(0x2028..=0x202e)
        .chain(0x2066..=0x2069)
    {
        let ch = char::from_u32(code).unwrap();
        let text = sanitize(&ch.to_string());
        assert!(
            text.starts_with('\\') && text.is_ascii() && !text.contains(ch),
            "{code:x}"
        );
    }
}
