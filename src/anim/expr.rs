//! Molang expressions as animations carry them: the wire form (`ExprBytesUtils` of mochafloats), a
//! parser for the ones in Bedrock files, and an evaluator for arithmetic, `math.*` and
//! `query.anim_time`. A query this client doesn't know is 0.

use crate::wire::{Reader, Res, Writer, bad};

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Unary(u8, Box<Expr>),
    Ternary(Box<[Expr; 3]>),
    Str(String),
    Statement(u8),
    Ident(String),
    Num(f32),
    Scope(Vec<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    Binary(u8, Box<[Expr; 2]>),
    Index(Box<[Expr; 2]>),
    Access(Box<Expr>, String),
}

/// Binary operators with how tightly they bind, in the order their wire numbers count.
const BINARY: [(&str, u32); 16] = [
    ("&&", 300),
    ("||", 200),
    ("<", 700),
    ("<=", 700),
    (">", 700),
    (">=", 700),
    ("+", 900),
    ("-", 900),
    ("*", 1000),
    ("/", 1000),
    ("->", 2000),
    ("??", 1),
    ("=", 1),
    ("?", 1),
    ("==", 500),
    ("!=", 500),
];
const CONDITIONAL: u8 = 13;
const MAX_DEPTH: usize = 128;

pub fn read_list(r: &mut Reader<'_>, depth: usize) -> Res<Vec<Expr>> {
    let n = r.count()?;
    (0..n).map(|_| read(r, depth)).collect()
}

fn read(r: &mut Reader<'_>, depth: usize) -> Res<Expr> {
    if depth >= MAX_DEPTH {
        return bad("expression nested too deep");
    }
    let d = depth + 1;
    Ok(match r.u8()? {
        0 => Expr::Unary(r.u8()?, Box::new(read(r, d)?)),
        1 => Expr::Ternary(Box::new([read(r, d)?, read(r, d)?, read(r, d)?])),
        2 => Expr::Str(r.string()?),
        3 => Expr::Statement(r.u8()?),
        4 => Expr::Ident(r.string()?),
        5 => Expr::Num(r.f32()?),
        6 => Expr::Scope(read_list(r, d)?),
        7 => Expr::Call(Box::new(read(r, d)?), read_list(r, d)?),
        8 => Expr::Binary(r.u8()?, Box::new([read(r, d)?, read(r, d)?])),
        9 => Expr::Index(Box::new([read(r, d)?, read(r, d)?])),
        10 => Expr::Access(Box::new(read(r, d)?), r.string()?),
        id => return bad(format!("unknown expression {id}")),
    })
}

pub fn write_list(w: &mut Writer, list: &[Expr]) {
    w.varint(list.len() as i32);
    for e in list {
        write(w, e);
    }
}

fn write(w: &mut Writer, e: &Expr) {
    match e {
        Expr::Unary(op, a) => {
            w.bytes(&[0, *op]);
            write(w, a);
        }
        Expr::Ternary(p) => {
            w.u8(1);
            p.iter().for_each(|e| write(w, e));
        }
        Expr::Str(s) => {
            w.u8(2);
            w.string(s);
        }
        Expr::Statement(op) => w.bytes(&[3, *op]),
        Expr::Ident(s) => {
            w.u8(4);
            w.string(s);
        }
        Expr::Num(n) => {
            w.u8(5);
            w.f32(*n);
        }
        Expr::Scope(l) => {
            w.u8(6);
            write_list(w, l);
        }
        Expr::Call(f, l) => {
            w.u8(7);
            write(w, f);
            write_list(w, l);
        }
        Expr::Binary(op, p) => {
            w.bytes(&[8, *op]);
            p.iter().for_each(|e| write(w, e));
        }
        Expr::Index(p) => {
            w.u8(9);
            p.iter().for_each(|e| write(w, e));
        }
        Expr::Access(a, s) => {
            w.u8(10);
            write(w, a);
            w.string(s);
        }
    }
}

/// The last expression's value, 0 for none. `time` is the animation's in seconds.
pub fn eval_list(list: &[Expr], time: f32) -> f32 {
    list.last().map_or(0.0, |e| eval(e, time))
}

pub fn eval(e: &Expr, time: f32) -> f32 {
    let truth = |b: bool| f32::from(u8::from(b));
    match e {
        Expr::Num(n) => *n,
        Expr::Unary(0, a) => truth(eval(a, time) == 0.0),
        Expr::Unary(1, a) => -eval(a, time),
        Expr::Unary(_, a) => eval(a, time),
        Expr::Ternary(p) => eval(if eval(&p[0], time) != 0.0 { &p[1] } else { &p[2] }, time),
        Expr::Scope(l) => eval_list(l, time),
        Expr::Binary(op, p) => {
            let (a, b) = (eval(&p[0], time), eval(&p[1], time));
            match op {
                0 => truth(a != 0.0 && b != 0.0),
                1 => truth(a != 0.0 || b != 0.0),
                2 => truth(a < b),
                3 => truth(a <= b),
                4 => truth(a > b),
                5 => truth(a >= b),
                6 => a + b,
                7 => a - b,
                8 => a * b,
                9 => if b == 0.0 { 0.0 } else { a / b },
                11 => a,
                14 => truth(a == b),
                15 => truth(a != b),
                _ => 0.0,
            }
        }
        Expr::Access(o, name) => match (&**o, name.as_str()) {
            (Expr::Ident(o), "anim_time") if o == "query" || o == "q" => time,
            (Expr::Ident(o), "pi") if o == "math" => std::f32::consts::PI,
            _ => 0.0,
        },
        Expr::Call(f, args) => match &**f {
            Expr::Access(o, name) if matches!(&**o, Expr::Ident(o) if o == "math") => {
                let a = |i: usize| args.get(i).map_or(0.0, |e| eval(e, time));
                math(name, a(0), a(1), a(2))
            }
            _ => 0.0,
        },
        Expr::Str(_) | Expr::Statement(_) | Expr::Ident(_) | Expr::Index(_) => 0.0,
    }
}

fn math(name: &str, a: f32, b: f32, c: f32) -> f32 {
    match name {
        "abs" => a.abs(),
        "sin" => a.to_radians().sin(),
        "cos" => a.to_radians().cos(),
        "asin" => a.asin().to_degrees(),
        "acos" => a.acos().to_degrees(),
        "atan" => a.atan().to_degrees(),
        "atan2" => a.atan2(b).to_degrees(),
        "ceil" => a.ceil(),
        "floor" => a.floor(),
        "round" => a.round(),
        "trunc" => a.trunc(),
        "sqrt" => a.sqrt(),
        "exp" => a.exp(),
        "ln" => a.ln(),
        "pow" => a.powf(b),
        "mod" => a % b,
        "min" => a.min(b),
        "max" => a.max(b),
        "clamp" => a.max(b).min(c),
        "lerp" => a + (b - a) * c,
        "hermite_blend" => 3.0 * a * a - 2.0 * a * a * a,
        _ => 0.0,
    }
}

pub fn parse(text: &str) -> Result<Vec<Expr>, String> {
    let mut p = Parser { s: text.as_bytes(), at: 0, depth: 0, branches: 0 };
    let mut out = Vec::new();
    loop {
        while p.eat(";") {}
        if p.at == p.s.len() {
            return Ok(out);
        }
        p.branches = 0;
        out.push(p.expr(0)?);
        if p.at != p.s.len() && !p.eat(";") {
            return Err(format!("cannot read '{text}' from character {}", p.at));
        }
    }
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
    depth: usize,
    // Left-associative operators and postfix accesses deepen the AST without
    // recursing in the parser. Bound its constructed branches too.
    branches: usize,
}

impl Parser<'_> {
    fn branch(&mut self) -> Result<(), String> {
        self.branches += 1;
        if self.branches >= MAX_DEPTH { Err("expression nested too deep".into()) } else { Ok(()) }
    }

    fn eat(&mut self, w: &str) -> bool {
        self.space();
        let yes = self.s[self.at..].starts_with(w.as_bytes());
        if yes {
            self.at += w.len();
            self.space();
        }
        yes
    }
    fn space(&mut self) {
        while self.s.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }
    fn word(&mut self) -> String {
        let from = self.at;
        while self.s.get(self.at).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
            self.at += 1;
        }
        String::from_utf8_lossy(&self.s[from..self.at]).to_ascii_lowercase()
    }
    fn expr(&mut self, min: u32) -> Result<Expr, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("expression nested too deep".into());
        }
        let mut left = self.unary()?;
        loop {
            self.space();
            let rest = &self.s[self.at..];
            // The longest operator that fits, so `<=` is not `<`.
            let Some((op, (text, bind))) = BINARY
                .iter()
                .enumerate()
                .filter(|(_, (t, _))| rest.starts_with(t.as_bytes()))
                .max_by_key(|(_, (t, _))| t.len())
            else {
                break;
            };
            if *bind <= min && !(op as u8 == CONDITIONAL && min == 0) {
                break;
            }
            self.at += text.len();
            self.branch()?;
            if op as u8 == CONDITIONAL {
                let yes = self.expr(0)?;
                let no = if self.eat(":") { self.expr(0)? } else { Expr::Num(0.0) };
                left = Expr::Ternary(Box::new([left, yes, no]));
            } else {
                let right = self.expr(*bind)?;
                left = Expr::Binary(op as u8, Box::new([left, right]));
            }
        }
        self.depth -= 1;
        Ok(left)
    }
    fn unary(&mut self) -> Result<Expr, String> {
        self.space();
        if self.eat("!") {
            self.branch()?;
            return Ok(Expr::Unary(0, Box::new(self.expr(1500)?)));
        }
        if self.eat("-") {
            self.branch()?;
            return Ok(match self.expr(1500)? {
                Expr::Num(n) => Expr::Num(-n),
                e => Expr::Unary(1, Box::new(e)),
            });
        }
        if self.eat("+") {
            return self.expr(1500);
        }
        if self.eat("(") {
            let e = self.expr(0)?;
            return if self.eat(")") { Ok(e) } else { Err("a bracket is not closed".into()) };
        }
        if self.eat("'") {
            let from = self.at;
            let end = self.s[from..].iter().position(|c| *c == b'\'').ok_or("a text is not closed")?;
            self.at += end + 1;
            return Ok(Expr::Str(String::from_utf8_lossy(&self.s[from..from + end]).into_owned()));
        }
        match self.s.get(self.at) {
            Some(c) if c.is_ascii_digit() || *c == b'.' => {
                let from = self.at;
                while let Some(c) = self.s.get(self.at) {
                    let exp = matches!(c, b'e' | b'E')
                        || (matches!(c, b'-' | b'+')
                            && self.at > from
                            && matches!(self.s[self.at - 1], b'e' | b'E'));
                    if !(c.is_ascii_digit() || *c == b'.' || exp) {
                        break;
                    }
                    self.at += 1;
                }
                let text = String::from_utf8_lossy(&self.s[from..self.at]).into_owned();
                text.parse().map(Expr::Num).map_err(|_| format!("bad number {text}"))
            }
            Some(c) if c.is_ascii_alphabetic() => {
                let name = self.word();
                if name == "return" {
                    self.branch()?;
                    return Ok(Expr::Unary(2, Box::new(self.expr(0)?)));
                }
                let mut e = match name.as_str() {
                    "true" => Expr::Num(1.0),
                    "false" => Expr::Num(0.0),
                    _ => Expr::Ident(name),
                };
                loop {
                    if self.eat(".") {
                        self.branch()?;
                        e = Expr::Access(Box::new(e), self.word());
                    } else if self.eat("(") {
                        self.branch()?;
                        let mut args = Vec::new();
                        while !self.eat(")") {
                            args.push(self.expr(0)?);
                            if !self.eat(",") && !self.s[self.at..].starts_with(b")") {
                                return Err("a call is not closed".into());
                            }
                        }
                        e = Expr::Call(Box::new(e), args);
                    } else {
                        return Ok(e);
                    }
                }
            }
            _ => Err("no value".into()),
        }
    }
}

#[cfg(test)]
mod depth_tests {
    use super::*;
    #[test]
    fn flat_operator_and_postfix_chains_cannot_escape_ast_depth_limit() {
        assert!(parse(&vec!["1"; 130].join("+")).is_err());
        assert!(parse(&format!("query{}", ".a".repeat(130))).is_err());
        let parsed = parse(&vec!["1"; 120].join("+")).unwrap();
        let mut w = Writer::default(); write_list(&mut w, &parsed);
        assert_eq!(read_list(&mut Reader::new(&w.0), 0).unwrap(), parsed);
    }
}
