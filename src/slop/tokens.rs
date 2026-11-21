use proc_macro2::{Span, TokenStream, TokenTree};

pub(super) fn paths(stream: TokenStream, emit: &mut impl FnMut(&[String], Span, Span)) {
    let tokens: Vec<_> = stream.into_iter().collect();
    let mut parts = Vec::new();
    let mut end = 0;
    for (index, token) in tokens.iter().enumerate() {
        if let TokenTree::Group(group) = token {
            paths(group.stream(), emit);
            continue;
        }
        let TokenTree::Ident(first) = token else {
            continue;
        };
        if index < end
            || (index >= 2 && colon(&tokens[index - 2..index]))
            || (index > 0 && punct(&tokens[index - 1], '$') && first != "crate")
        {
            continue;
        }
        parts.clear();
        parts.push(name(first));
        end = index + 1;
        let mut last = first.span();
        while let Some([a, b, TokenTree::Ident(next)]) = tokens.get(end..end + 3) {
            if !punct(a, ':') || !punct(b, ':') {
                break;
            }
            parts.push(name(next));
            last = next.span();
            end += 3;
        }
        if parts.len() > 1 {
            emit(&parts, first.span(), last);
        }
    }
}

fn colon(tokens: &[TokenTree]) -> bool {
    matches!(tokens, [a, b] if punct(a, ':') && punct(b, ':'))
}

fn punct(token: &TokenTree, expected: char) -> bool {
    matches!(token, TokenTree::Punct(mark) if mark.as_char() == expected)
}

fn name(ident: &proc_macro2::Ident) -> String {
    let name = ident.to_string();
    name.strip_prefix("r#").unwrap_or(&name).to_owned()
}
