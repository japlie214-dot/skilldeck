/// Strips ECMA-48 CSI/OSC ANSI escape sequences, C0/C1 controls (except `\n` and `\t`),
/// and adversarial invisible/bidi Unicode characters before terminal output or logging.
pub fn sanitize_terminal_text(input: &str) -> String {
    let stripped_bytes = strip_ansi_escapes::strip(input.as_bytes());
    let stripped = String::from_utf8_lossy(&stripped_bytes);
    let mut out = String::with_capacity(stripped.len());

    let mut chars = stripped.chars().peekable();
    while let Some(ch) = chars.next() {
        // Strip any residual ESC sequences (e.g. OSC terminated by ST `ESC \` if missed)
        if ch == '\x1b' {
            if let Some(&next) = chars.peek()
                && next == ']'
            {
                chars.next();
                while let Some(c) = chars.next() {
                    if c == '\x07' {
                        break;
                    }
                    if c == '\x1b' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
                continue;
            }
            continue;
        }
        if is_adversarial_bidi(ch) || is_unicode_tag(ch) || is_zero_width(ch) {
            continue;
        }
        if ch.is_control() && ch != '\n' && ch != '\t' {
            continue;
        }
        out.push(ch);
    }

    out
}

pub fn is_adversarial_bidi(ch: char) -> bool {
    matches!(
        ch as u32,
        0x202A..=0x202E | 0x2066..=0x2069 | 0x200E | 0x200F | 0x061C
    )
}

pub fn is_unicode_tag(ch: char) -> bool {
    matches!(ch as u32, 0xE0000..=0xE007F)
}

pub fn is_zero_width(ch: char) -> bool {
    matches!(ch as u32, 0x200B..=0x200D | 0x2060)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_osc8_and_bidi() {
        let evil = "safe-\x1b]8;;https://evil.example\x07click\x1b]8;;\x07-\u{202E}txt";
        let clean = sanitize_terminal_text(evil);
        assert!(!clean.contains('\x1b'));
        assert!(!clean.contains('\u{202E}'));
        assert!(!clean.contains("evil.example"));
        assert!(clean.contains("safe-click-txt"));
    }
}
