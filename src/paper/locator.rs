use std::borrow::Cow;

pub(super) fn canonical(url: &str) -> Cow<'_, str> {
    let (base, fragment) = url
        .split_once('#')
        .map_or((url, ""), |(base, _)| (base, &url[base.len()..]));
    let Some((path, query)) = base.split_once('?') else {
        return Cow::Borrowed(url);
    };
    if !query.split('&').any(is_credential) {
        return Cow::Borrowed(url);
    }
    let mut clean = path.to_owned();
    let mut separator = '?';
    for param in query
        .split('&')
        .filter(|p| !p.is_empty() && !is_credential(p))
    {
        clean.push(separator);
        clean.push_str(param);
        separator = '&';
    }
    clean.push_str(fragment);
    Cow::Owned(clean)
}

fn is_credential(param: &str) -> bool {
    let name = param.split_once('=').map_or(param, |(name, _)| name);
    let mut bytes = name.bytes();
    let mut decoded = Vec::new();
    while let Some(byte) = bytes.next() {
        let value = if byte == b'%' {
            let hex = |b: u8| (b as char).to_digit(16).map(|n| n as u8);
            match (bytes.next().and_then(hex), bytes.next().and_then(hex)) {
                (Some(high), Some(low)) => (high << 4) | low,
                _ => return false,
            }
        } else {
            byte
        };
        decoded.push(value.to_ascii_lowercase());
    }
    matches!(
        decoded.as_slice(),
        b"mailto" | b"api_key" | b"email" | b"token"
    )
}

pub(super) fn encode_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char)
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
