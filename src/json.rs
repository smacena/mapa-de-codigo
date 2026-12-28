//! JSON mínimo próprio (parse + serialização), só com a biblioteca padrão.
//! Limites defensivos: profundidade máxima e tamanho de entrada são
//! responsabilidade de quem chama (arquivo de índice e corpo HTTP têm teto).

use std::collections::BTreeMap;
use std::fmt::Write as _;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Value>),
    Obj(BTreeMap<String, Value>),
}

impl Value {
    pub fn obj(pairs: Vec<(&str, Value)>) -> Value {
        let mut m = BTreeMap::new();
        for (k, v) in pairs {
            m.insert(k.to_string(), v);
        }
        Value::Obj(m)
    }
    pub fn s(v: &str) -> Value {
        Value::Str(v.to_string())
    }
    pub fn n(v: usize) -> Value {
        Value::Num(v as f64)
    }
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(m) => m.get(key),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_arr(&self) -> Option<&Vec<Value>> {
        match self {
            Value::Arr(a) => Some(a),
            _ => None,
        }
    }
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Value::Num(n) if *n >= 0.0 && n.fract() == 0.0 && *n <= u64::MAX as f64 => {
                Some(*n as u64)
            }
            _ => None,
        }
    }

    pub fn to_string_compact(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut String) {
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(true) => out.push_str("true"),
            Value::Bool(false) => out.push_str("false"),
            Value::Num(n) => {
                if n.fract() == 0.0 && n.abs() < 9.007_199_254_740_992e15 {
                    let _ = write!(out, "{}", *n as i64);
                } else {
                    let _ = write!(out, "{n}");
                }
            }
            Value::Str(s) => write_escaped(out, s),
            Value::Arr(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    v.write(out);
                }
                out.push(']');
            }
            Value::Obj(m) => {
                out.push('{');
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_escaped(out, k);
                    out.push(':');
                    v.write(out);
                }
                out.push('}');
            }
        }
    }
}

fn write_escaped(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

const MAX_DEPTH: usize = 100;

pub fn parse(input: &str) -> Result<Value, String> {
    let bytes = input.as_bytes();
    let mut p = Parser { b: bytes, pos: 0 };
    p.skip_ws();
    let v = p.value(0)?;
    p.skip_ws();
    if p.pos != bytes.len() {
        return Err(format!("JSON: conteúdo extra na posição {}", p.pos));
    }
    Ok(v)
}

struct Parser<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.b.len() && matches!(self.b[self.pos], b' ' | b'\t' | b'\n' | b'\r') {
            self.pos += 1;
        }
    }
    fn peek(&self) -> Result<u8, String> {
        self.b.get(self.pos).copied().ok_or_else(|| "JSON: fim inesperado".to_string())
    }
    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err("JSON: profundidade máxima excedida".into());
        }
        match self.peek()? {
            b'{' => {
                self.pos += 1;
                let mut map = BTreeMap::new();
                self.skip_ws();
                if self.peek()? == b'}' {
                    self.pos += 1;
                    return Ok(Value::Obj(map));
                }
                loop {
                    self.skip_ws();
                    let key = match self.value(depth + 1)? {
                        Value::Str(s) => s,
                        _ => return Err("JSON: chave de objeto não é string".into()),
                    };
                    self.skip_ws();
                    if self.peek()? != b':' {
                        return Err("JSON: esperado ':'".into());
                    }
                    self.pos += 1;
                    self.skip_ws();
                    let val = self.value(depth + 1)?;
                    map.insert(key, val);
                    self.skip_ws();
                    match self.peek()? {
                        b',' => self.pos += 1,
                        b'}' => {
                            self.pos += 1;
                            return Ok(Value::Obj(map));
                        }
                        _ => return Err("JSON: esperado ',' ou '}'".into()),
                    }
                }
            }
            b'[' => {
                self.pos += 1;
                let mut arr = Vec::new();
                self.skip_ws();
                if self.peek()? == b']' {
                    self.pos += 1;
                    return Ok(Value::Arr(arr));
                }
                loop {
                    self.skip_ws();
                    arr.push(self.value(depth + 1)?);
                    if arr.len() > 2_000_000 {
                        return Err("JSON: array grande demais".into());
                    }
                    self.skip_ws();
                    match self.peek()? {
                        b',' => self.pos += 1,
                        b']' => {
                            self.pos += 1;
                            return Ok(Value::Arr(arr));
                        }
                        _ => return Err("JSON: esperado ',' ou ']'".into()),
                    }
                }
            }
            b'"' => Ok(Value::Str(self.string()?)),
            b't' => self.lit("true", Value::Bool(true)),
            b'f' => self.lit("false", Value::Bool(false)),
            b'n' => self.lit("null", Value::Null),
            _ => self.number(),
        }
    }
    fn lit(&mut self, word: &str, v: Value) -> Result<Value, String> {
        if self.b[self.pos..].starts_with(word.as_bytes()) {
            self.pos += word.len();
            Ok(v)
        } else {
            Err(format!("JSON: literal inválido na posição {}", self.pos))
        }
    }
    fn number(&mut self) -> Result<Value, String> {
        let start = self.pos;
        while self.pos < self.b.len()
            && matches!(self.b[self.pos], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
        {
            self.pos += 1;
        }
        if start == self.pos {
            return Err(format!("JSON: valor inválido na posição {}", self.pos));
        }
        let txt = std::str::from_utf8(&self.b[start..self.pos]).map_err(|_| "JSON: utf8")?;
        txt.parse::<f64>()
            .map(Value::Num)
            .map_err(|_| format!("JSON: número inválido '{txt}'"))
    }
    fn hex4(&mut self) -> Result<u32, String> {
        if self.pos + 4 > self.b.len() {
            return Err("JSON: \\u incompleto".into());
        }
        let txt = std::str::from_utf8(&self.b[self.pos..self.pos + 4]).map_err(|_| "JSON: utf8")?;
        self.pos += 4;
        u32::from_str_radix(txt, 16).map_err(|_| "JSON: \\u inválido".into())
    }
    fn string(&mut self) -> Result<String, String> {
        // assume byte atual == '"'
        self.pos += 1;
        let mut out = String::new();
        loop {
            let c = self.peek()?;
            match c {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let e = self.peek()?;
                    self.pos += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hi = self.hex4()?;
                            if (0xD800..0xDC00).contains(&hi) {
                                // par surrogate
                                if self.pos + 2 <= self.b.len()
                                    && &self.b[self.pos..self.pos + 2] == b"\\u"
                                {
                                    self.pos += 2;
                                    let lo = self.hex4()?;
                                    let cp = 0x10000 + ((hi - 0xD800) << 10) + (lo.wrapping_sub(0xDC00) & 0x3FF);
                                    out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                                } else {
                                    out.push('\u{FFFD}');
                                }
                            } else {
                                out.push(char::from_u32(hi).unwrap_or('\u{FFFD}'));
                            }
                        }
                        _ => return Err("JSON: escape inválido".into()),
                    }
                }
                _ => {
                    if c < 0x20 {
                        return Err("JSON: controle sem escape em string".into());
                    }
                    if c < 0x80 {
                        // caminho rápido: copia o trecho ASCII inteiro de uma vez
                        let start = self.pos;
                        while self.pos < self.b.len() {
                            let b = self.b[self.pos];
                            if b < 0x20 || b >= 0x80 || b == b'"' || b == b'\\' {
                                break;
                            }
                            self.pos += 1;
                        }
                        let trecho = std::str::from_utf8(&self.b[start..self.pos])
                            .map_err(|_| "JSON: utf8 inválido")?;
                        out.push_str(trecho);
                    } else {
                        // um char UTF-8 multibyte: comprimento pelo byte inicial
                        let len = if c >= 0xF0 {
                            4
                        } else if c >= 0xE0 {
                            3
                        } else if c >= 0xC0 {
                            2
                        } else {
                            return Err("JSON: utf8 inválido".into());
                        };
                        if self.pos + len > self.b.len() {
                            return Err("JSON: utf8 incompleto".into());
                        }
                        let s = std::str::from_utf8(&self.b[self.pos..self.pos + len])
                            .map_err(|_| "JSON: utf8 inválido")?;
                        let ch = s.chars().next().ok_or("JSON: fim inesperado")?;
                        out.push(ch);
                        self.pos += len;
                    }
                }
            }
            if out.len() > 16 * 1024 * 1024 {
                return Err("JSON: string grande demais".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let v = Value::obj(vec![
            ("a", Value::n(3)),
            ("b", Value::Arr(vec![Value::s("x\ny\"z"), Value::Bool(true), Value::Null])),
        ]);
        let txt = v.to_string_compact();
        assert_eq!(parse(&txt).unwrap(), v);
    }

    #[test]
    fn rejeita_lixo_e_profundidade() {
        assert!(parse("{").is_err());
        assert!(parse("{} lixo").is_err());
        let fundo = "[".repeat(500);
        assert!(parse(&fundo).is_err());
    }

    #[test]
    fn unicode_escape() {
        assert_eq!(parse(r#""A""#).unwrap(), Value::s("A"));
        assert_eq!(parse(r#""\ud83d\ude00""#).unwrap(), Value::s("😀"));
    }
}
