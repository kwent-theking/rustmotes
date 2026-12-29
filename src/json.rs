//! A small JSON reader for emote and language files. Object keys keep their order.

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(text: &str) -> Result<Json, String> {
        let text = text.trim_start_matches('\u{feff}');
        let mut p = Parser { s: text.as_bytes(), at: 0, depth: 0 };
        let v = p.value()?;
        p.space();
        if p.at != p.s.len() {
            return Err(format!("text after the end at byte {}", p.at));
        }
        Ok(v)
    }
    pub fn get(&self, key: &str) -> Option<&Json> {
        self.entries().iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
    pub fn entries(&self) -> &[(String, Json)] {
        if let Json::Obj(o) = self { o } else { &[] }
    }
    pub fn items(&self) -> &[Json] {
        if let Json::Arr(a) = self { a } else { &[] }
    }
    pub fn str(&self) -> Option<&str> {
        if let Json::Str(s) = self { Some(s) } else { None }
    }
    /// A number, also one written as a string, as gson's `getAsFloat` takes it.
    pub fn num(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            Json::Str(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
    pub fn f32(&self) -> Option<f32> {
        self.num().map(|n| n as f32)
    }
    pub fn bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            Json::Str(s) => Some(s.eq_ignore_ascii_case("true")),
            _ => None,
        }
    }
    pub fn write(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Num(n) => out.push_str(&n.to_string()),
            Json::Str(s) => quote(s, out),
            Json::Arr(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    v.write(out);
                }
                out.push(']');
            }
            Json::Obj(o) => {
                out.push('{');
                for (i, (k, v)) in o.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    quote(k, out);
                    out.push(':');
                    v.write(out);
                }
                out.push('}');
            }
        }
    }
}

fn quote(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    fn space(&mut self) {
        while self.s.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }
    fn err<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("{what} at byte {}", self.at))
    }
    fn eat(&mut self, c: u8) -> bool {
        self.space();
        let yes = self.s.get(self.at) == Some(&c);
        self.at += usize::from(yes);
        yes
    }
    fn word(&mut self, w: &str, v: Json) -> Result<Json, String> {
        if self.s[self.at..].starts_with(w.as_bytes()) {
            self.at += w.len();
            Ok(v)
        } else {
            self.err("unknown word")
        }
    }
    fn value(&mut self) -> Result<Json, String> {
        self.space();
        if self.depth > 128 {
            return self.err("nested too deep");
        }
        self.depth += 1;
        let v = match self.s.get(self.at) {
            None => self.err("the text ends early"),
            Some(b'{') => {
                self.at += 1;
                let mut out = Vec::new();
                if !self.eat(b'}') {
                    loop {
                        self.space();
                        let k = self.string()?;
                        if !self.eat(b':') {
                            return self.err("no colon");
                        }
                        out.push((k, self.value()?));
                        if self.eat(b',') {
                            continue;
                        }
                        if self.eat(b'}') {
                            break;
                        }
                        return self.err("object not closed");
                    }
                }
                Ok(Json::Obj(out))
            }
            Some(b'[') => {
                self.at += 1;
                let mut out = Vec::new();
                if !self.eat(b']') {
                    loop {
                        out.push(self.value()?);
                        if self.eat(b',') {
                            continue;
                        }
                        if self.eat(b']') {
                            break;
                        }
                        return self.err("array not closed");
                    }
                }
                Ok(Json::Arr(out))
            }
            Some(b'"') => self.string().map(Json::Str),
            Some(b't') => self.word("true", Json::Bool(true)),
            Some(b'f') => self.word("false", Json::Bool(false)),
            Some(b'n') => self.word("null", Json::Null),
            Some(_) => {
                let from = self.at;
                while self
                    .s
                    .get(self.at)
                    .is_some_and(|c| c.is_ascii_digit() || b"+-.eE".contains(c))
                {
                    self.at += 1;
                }
                let text = std::str::from_utf8(&self.s[from..self.at]).unwrap_or("");
                match text.parse() {
                    Ok(n) => Ok(Json::Num(n)),
                    Err(_) => self.err("not a value"),
                }
            }
        };
        self.depth -= 1;
        v
    }
    fn string(&mut self) -> Result<String, String> {
        if self.s.get(self.at) != Some(&b'"') {
            return self.err("no string");
        }
        self.at += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let Some(&c) = self.s.get(self.at) else {
                return self.err("string not closed");
            };
            self.at += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    let e = self.s.get(self.at).copied().unwrap_or(0);
                    self.at += 1;
                    let ch = match e {
                        b'n' => '\n',
                        b't' => '\t',
                        b'r' => '\r',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'"' | b'\\' | b'/' => e as char,
                        b'u' => {
                            let mut u = self.hex()?;
                            if (0xD800..0xDC00).contains(&u)
                                && self.s[self.at..].starts_with(b"\\u")
                            {
                                self.at += 2;
                                let low = self.hex()?;
                                u = 0x10000 + ((u - 0xD800) << 10) + low.wrapping_sub(0xDC00) % 0x400;
                            }
                            char::from_u32(u).unwrap_or('\u{fffd}')
                        }
                        _ => return self.err("unknown escape"),
                    };
                    out.extend(ch.encode_utf8(&mut [0; 4]).bytes());
                }
                c => out.push(c),
            }
        }
        String::from_utf8(out).map_err(|_| "not UTF-8".into())
    }
    fn hex(&mut self) -> Result<u32, String> {
        let v = self
            .s
            .get(self.at..self.at + 4)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u32::from_str_radix(h, 16).ok());
        self.at += 4;
        v.ok_or_else(|| "bad \\u escape".into())
    }
}
