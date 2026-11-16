use serde_json::{Map, Value};

#[derive(Debug)]
pub struct Mapping {
    pub metadata: Map<String, Value>,
    pub units: Map<String, Value>,
    pub entries: Vec<Map<String, Value>>,
    pub ports: Vec<Map<String, Value>>,
    pub external: Map<String, Value>,
}

#[derive(Debug, PartialEq)]
enum Token {
    String(String),
    Word(String),
    Mark(char),
}

fn lex(text: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        if c == '#' {
            for (_, c) in chars.by_ref() {
                if c == '\n' {
                    break;
                }
            }
            continue;
        }
        if "[]=,{}".contains(c) {
            tokens.push(Token::Mark(c));
            continue;
        }
        if c == '"' {
            let mut end = None;
            let mut escaped = false;
            for (j, c) in chars.by_ref() {
                if c == '"' && !escaped {
                    end = Some(j + 1);
                    break;
                }
                escaped = c == '\\' && !escaped;
            }
            let end = end.ok_or("unterminated quoted string")?;
            tokens.push(Token::String(
                serde_json::from_str(&text[i..end]).map_err(|e| e.to_string())?,
            ));
        } else if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            let mut word = c.to_string();
            while let Some((_, c)) = chars.peek() {
                if c.is_ascii_alphanumeric() || "_-./".contains(*c) {
                    word.push(*c);
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(Token::Word(word));
        } else {
            return Err(format!("unsupported TOML character {c:?}"));
        }
    }
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}
impl Parser {
    fn mark(&mut self, mark: char) -> bool {
        if self.tokens.get(self.at) == Some(&Token::Mark(mark)) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn need(&mut self, mark: char) -> Result<(), String> {
        if self.mark(mark) {
            Ok(())
        } else {
            Err(format!("expected {mark} at token {}", self.at))
        }
    }
    fn key(&mut self) -> Result<String, String> {
        match self.tokens.get(self.at) {
            Some(Token::String(s) | Token::Word(s)) => {
                let key = s.clone();
                self.at += 1;
                Ok(key)
            }
            _ => Err(format!("expected key at token {}", self.at)),
        }
    }
    fn value(&mut self) -> Result<Value, String> {
        if self.mark('[') {
            let mut values = Vec::new();
            if self.mark(']') {
                return Ok(Value::Array(values));
            }
            loop {
                values.push(self.value()?);
                if self.mark(']') {
                    break;
                }
                self.need(',')?;
                if self.mark(']') {
                    break;
                }
            }
            return Ok(Value::Array(values));
        }
        if self.mark('{') {
            let mut values = Map::new();
            if self.mark('}') {
                return Ok(Value::Object(values));
            }
            loop {
                let (key, value) = self.assignment()?;
                if values.insert(key.clone(), value).is_some() {
                    return Err(format!("duplicate key {key}"));
                }
                if self.mark('}') {
                    break;
                }
                self.need(',')?;
                if self.mark('}') {
                    break;
                }
            }
            return Ok(Value::Object(values));
        }
        let token = self.tokens.get(self.at).ok_or("missing value")?;
        self.at += 1;
        match token {
            Token::String(s) => Ok(Value::String(s.clone())),
            Token::Word(s) if s == "true" || s == "false" => Ok(Value::Bool(s == "true")),
            Token::Word(s) => s
                .parse::<u64>()
                .map(Value::from)
                .map_err(|_| format!("unsupported value {s}")),
            _ => Err("invalid value".into()),
        }
    }
    fn assignment(&mut self) -> Result<(String, Value), String> {
        let key = self.key()?;
        self.need('=')?;
        Ok((key, self.value()?))
    }
}

pub fn parse_map(text: &str) -> Result<Mapping, String> {
    let mut p = Parser {
        tokens: lex(text)?,
        at: 0,
    };
    let mut out = Mapping {
        metadata: Map::new(),
        units: Map::new(),
        entries: Vec::new(),
        ports: Vec::new(),
        external: Map::new(),
    };
    let mut section = "metadata".to_string();
    while p.at < p.tokens.len() {
        if p.mark('[') {
            let array = p.mark('[');
            section = p.key()?;
            p.need(']')?;
            if array {
                p.need(']')?;
            }
            match (section.as_str(), array) {
                ("entry", true) => out.entries.push(Map::new()),
                ("rust_port", true) => out.ports.push(Map::new()),
                ("units" | "external", false) => (),
                _ => return Err(format!("unsupported table {section}")),
            }
        } else {
            let (key, value) = p.assignment()?;
            let target = match section.as_str() {
                "metadata" => &mut out.metadata,
                "units" => &mut out.units,
                "entry" => out.entries.last_mut().unwrap(),
                "rust_port" => out.ports.last_mut().unwrap(),
                "external" => &mut out.external,
                _ => return Err("invalid table".into()),
            };
            if target.insert(key.clone(), value).is_some() {
                return Err(format!("duplicate key {key}"));
            }
        }
    }
    Ok(out)
}
