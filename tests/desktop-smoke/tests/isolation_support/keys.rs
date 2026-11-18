pub fn key_code(name: &str) -> Option<u16> {
    let lowered = name.to_ascii_lowercase();
    let named = match lowered.as_str() {
        "enter" | "return" => 0x0D,
        "escape" | "esc" => 0x1B,
        "tab" => 0x09,
        "backspace" => 0x08,
        "space" => 0x20,
        "delete" => 0x2E,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        _ => 0,
    };
    if named != 0 {
        return Some(named);
    }
    if let [byte] = lowered.as_bytes() {
        if byte.is_ascii_alphanumeric() {
            return Some(u16::from(byte.to_ascii_uppercase()));
        }
    }
    let number: u16 = lowered.strip_prefix('f')?.parse().ok()?;
    (1..=12).contains(&number).then(|| 0x70 + number - 1)
}
