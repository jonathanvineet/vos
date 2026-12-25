//! Sums as people write them: `12*7`, `50 + 10%`, `sqrt 2`, `3 times 4`. Used by the
//! calculator and by the rules. There is no library for the functions, so they are here.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

const PI: f64 = core::f64::consts::PI;
const LN_2: f64 = core::f64::consts::LN_2;
/// Brackets in brackets that are followed.
const DEEPEST: usize = 50;
const LONGEST: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wrong {
    /// It is not a sum, or not all of one.
    Unfinished,
    ByZero,
    TooLarge,
    /// Such as the square root of -1.
    NoAnswer,
}

impl Wrong {
    pub fn why(self) -> &'static str {
        match self {
            Wrong::Unfinished => "That is not a whole sum",
            Wrong::ByZero => "Nothing can be divided by zero",
            Wrong::TooLarge => "That is too large",
            Wrong::NoAnswer => "That has no answer",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Number(f64),
    /// One of `+-*/^%()`.
    Sign(u8),
    Call(Function),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Function {
    Sqrt,
    Sin,
    Cos,
    Tan,
    Ln,
    Log,
    Exp,
    Abs,
    Round,
}

const WORDS: [(&str, Part); 25] = [
    ("plus", Part::Sign(b'+')),
    ("minus", Part::Sign(b'-')),
    ("less", Part::Sign(b'-')),
    ("times", Part::Sign(b'*')),
    ("x", Part::Sign(b'*')),
    ("of", Part::Sign(b'*')),
    ("multiplied", Part::Sign(b'*')),
    ("over", Part::Sign(b'/')),
    ("divided", Part::Sign(b'/')),
    ("percent", Part::Sign(b'%')),
    ("pi", Part::Number(PI)),
    ("e", Part::Number(core::f64::consts::E)),
    ("sqrt", Part::Call(Function::Sqrt)),
    ("root", Part::Call(Function::Sqrt)),
    ("sin", Part::Call(Function::Sin)),
    ("sine", Part::Call(Function::Sin)),
    ("cos", Part::Call(Function::Cos)),
    ("cosine", Part::Call(Function::Cos)),
    ("tan", Part::Call(Function::Tan)),
    ("ln", Part::Call(Function::Ln)),
    ("log", Part::Call(Function::Log)),
    ("exp", Part::Call(Function::Exp)),
    ("abs", Part::Call(Function::Abs)),
    ("round", Part::Call(Function::Round)),
    ("squared", Part::Sign(b'2')),
];

fn split(text: &str) -> Result<Vec<Part>, Wrong> {
    let b = text.as_bytes();
    if b.len() > LONGEST {
        return Err(Wrong::Unfinished);
    }
    let mut all: Vec<Part> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        match b[i] {
            b' ' => i += 1,
            b'0'..=b'9' | b'.' => {
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.' || b[i] == b',') {
                    i += 1;
                }
                // 1.5e9 and 2e-3, as answers are written.
                let mut n = i + 1;
                if n < b.len() && b[i] == b'e' && matches!(b[n], b'-' | b'+') {
                    n += 1;
                }
                if n < b.len() && b[i] == b'e' && b[n].is_ascii_digit() {
                    while n < b.len() && b[n].is_ascii_digit() {
                        n += 1;
                    }
                    i = n;
                }
                let digits: String = grouped(&text[start..i]).ok_or(Wrong::Unfinished)?;
                all.push(Part::Number(digits.parse().map_err(|_| Wrong::Unfinished)?));
            }
            c @ (b'+' | b'-' | b'*' | b'/' | b'^' | b'%' | b'(' | b')') => {
                all.push(Part::Sign(c));
                i += 1;
            }
            c if c.is_ascii_alphabetic() => {
                while i < b.len() && b[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let word = text[start..i].to_ascii_lowercase();
                // "divided by", "the square root of"
                let after = |p: Part| all.last() == Some(&p);
                match word.as_str() {
                    "by" if after(Part::Sign(b'/')) || after(Part::Sign(b'*')) => continue,
                    "of" if matches!(all.last(), Some(Part::Call(_))) => continue,
                    "the" | "square" => continue,
                    _ => {}
                }
                let (_, p) = WORDS.iter().find(|(w, _)| *w == word).ok_or(Wrong::Unfinished)?;
                if *p == Part::Sign(b'2') {
                    all.extend([Part::Sign(b'^'), Part::Number(2.0)]);
                } else {
                    all.push(*p);
                }
            }
            _ => return Err(Wrong::Unfinished),
        }
    }
    Ok(all)
}

/// 1,250,000 without its commas. Commas anywhere else mean something else.
fn grouped(s: &str) -> Option<String> {
    if s.contains(',') {
        let whole = s.split('.').next()?;
        let mut parts = whole.split(',');
        let first = parts.next()?;
        if !(1..=3).contains(&first.len()) || !parts.all(|p| p.len() == 3) || s[whole.len()..].contains(',') {
            return None;
        }
    }
    Some(s.chars().filter(|c| *c != ',').collect())
}

struct Reader {
    parts: Vec<Part>,
    at: usize,
    depth: usize,
}

/// What it comes to.
pub fn evaluate(text: &str) -> Result<f64, Wrong> {
    let mut r = Reader { parts: split(text)?, at: 0, depth: 0 };
    let v = r.sum()?;
    // Brackets still open at the end are closed there.
    if r.at < r.parts.len() {
        return Err(Wrong::Unfinished);
    }
    check(v)
}

fn check(v: f64) -> Result<f64, Wrong> {
    if v.is_nan() {
        Err(Wrong::NoAnswer)
    } else if v.is_infinite() {
        Err(Wrong::TooLarge)
    } else {
        Ok(v)
    }
}

impl Reader {
    fn peek(&self) -> Option<Part> {
        self.parts.get(self.at).copied()
    }

    fn take(&mut self, c: u8) -> bool {
        let yes = self.peek() == Some(Part::Sign(c));
        self.at += yes as usize;
        yes
    }

    fn sum(&mut self) -> Result<f64, Wrong> {
        self.depth += 1;
        if self.depth > DEEPEST {
            return Err(Wrong::Unfinished);
        }
        let mut v = self.product()?.0;
        loop {
            let sign = if self.take(b'+') {
                1.0
            } else if self.take(b'-') {
                -1.0
            } else {
                break;
            };
            // 50 + 10% is 55, as on every calculator.
            let (n, percent) = self.product()?;
            v += sign * if percent { v * n } else { n };
        }
        self.depth -= 1;
        Ok(v)
    }

    /// Also whether it is nothing but a percentage.
    fn product(&mut self) -> Result<(f64, bool), Wrong> {
        let (mut v, mut percent) = self.signed()?;
        loop {
            if self.take(b'*') {
                v *= self.signed()?.0;
            } else if self.take(b'/') {
                let by = self.signed()?.0;
                if by == 0.0 {
                    return Err(Wrong::ByZero);
                }
                v /= by;
            } else if matches!(self.peek(), Some(Part::Sign(b'(') | Part::Call(_) | Part::Number(_)))
                && !matches!((self.parts[self.at - 1], self.peek()), (Part::Number(_), Some(Part::Number(n))) if n != PI && n != core::f64::consts::E)
            {
                // 2(3+4), 2 pi
                v *= self.signed()?.0;
            } else {
                return Ok((v, percent));
            }
            percent = false;
        }
    }

    fn signed(&mut self) -> Result<(f64, bool), Wrong> {
        let mut negative = false;
        loop {
            if self.take(b'-') {
                negative = !negative;
            } else if !self.take(b'+') {
                break;
            }
        }
        let (v, percent) = self.power()?;
        Ok((if negative { -v } else { v }, percent))
    }

    fn power(&mut self) -> Result<(f64, bool), Wrong> {
        self.depth += 1;
        if self.depth > DEEPEST {
            return Err(Wrong::Unfinished);
        }
        let mut v = self.value()?;
        if self.take(b'^') {
            v = check(pow(v, self.signed()?.0))?;
        }
        let mut percent = false;
        while self.take(b'%') {
            v /= 100.0;
            percent = true;
        }
        self.depth -= 1;
        Ok((v, percent))
    }

    fn value(&mut self) -> Result<f64, Wrong> {
        let p = self.peek().ok_or(Wrong::Unfinished)?;
        self.at += 1;
        match p {
            Part::Number(n) => Ok(n),
            Part::Sign(b'(') => {
                let v = self.sum()?;
                if !self.take(b')') && self.at < self.parts.len() {
                    return Err(Wrong::Unfinished);
                }
                Ok(v)
            }
            Part::Call(f) => {
                let v = self.signed()?.0;
                check(match f {
                    Function::Sqrt => sqrt(v),
                    Function::Sin => sin(v),
                    Function::Cos => sin(v + PI / 2.0),
                    Function::Tan => sin(v) / sin(v + PI / 2.0),
                    Function::Ln => ln(v),
                    Function::Log => ln(v) / core::f64::consts::LN_10,
                    Function::Exp => exp(v),
                    Function::Abs => v.max(-v),
                    Function::Round => floor(v + 0.5),
                })
            }
            Part::Sign(_) => Err(Wrong::Unfinished),
        }
    }
}

fn floor(v: f64) -> f64 {
    // From here on every number is whole.
    if !(-4e15..4e15).contains(&v) {
        return v;
    }
    let t = v as i64 as f64;
    if t > v { t - 1.0 } else { t }
}

fn sqrt(v: f64) -> f64 {
    if v < 0.0 {
        return f64::NAN;
    }
    if v == 0.0 || v.is_infinite() {
        return v;
    }
    // Half the exponent is close, and each step doubles the digits.
    let mut r = f64::from_bits((v.to_bits() >> 1) + (1023 << 51));
    for _ in 0..6 {
        r = (r + v / r) / 2.0;
    }
    // The nearest whole number if it is exact.
    let whole = floor(r + 0.5);
    if whole * whole == v { whole } else { r }
}

fn exp(v: f64) -> f64 {
    if v > 710.0 {
        return f64::INFINITY;
    }
    if v < -745.0 {
        return 0.0;
    }
    let k = floor(v / LN_2 + 0.5);
    let r = v - k * LN_2;
    let (mut term, mut all) = (1.0, 1.0);
    for n in 1..22 {
        term *= r / n as f64;
        all += term;
    }
    // In two halves, since 2^k alone may not fit.
    let half = floor(k / 2.0);
    all * whole_power(2.0, half as i64) * whole_power(2.0, (k - half) as i64)
}

fn ln(v: f64) -> f64 {
    if v <= 0.0 {
        return f64::NAN;
    }
    // Too small for a full exponent.
    if v < 1e-300 {
        return ln(v * 1e200) - 200.0 * core::f64::consts::LN_10;
    }
    let mut k = (v.to_bits() >> 52) as i64 - 1023;
    let mut m = f64::from_bits(v.to_bits() & ((1 << 52) - 1) | 1023 << 52);
    if m > core::f64::consts::SQRT_2 {
        m /= 2.0;
        k += 1;
    }
    let s = (m - 1.0) / (m + 1.0);
    let (mut term, mut all) = (s, 0.0);
    for n in 0..20 {
        all += term / (2 * n + 1) as f64;
        term *= s * s;
    }
    2.0 * all + k as f64 * LN_2
}

fn sin(v: f64) -> f64 {
    // Beyond this nothing is left of the part that matters.
    if !(-1e9..1e9).contains(&v) {
        return f64::NAN;
    }
    let k = floor(v / PI + 0.5);
    let r = v - k * PI;
    let (mut term, mut all) = (r, r);
    for n in 1..12 {
        term *= -r * r / ((2 * n) * (2 * n + 1)) as f64;
        all += term;
    }
    // The sine of pi is 0, not 1e-16.
    let all = if all.max(-all) < 1e-15 { 0.0 } else { all };
    if k as i64 % 2 == 0 { all } else { -all }
}

fn whole_power(base: f64, n: i64) -> f64 {
    let (mut v, mut b, mut left) = (1.0, base, n.unsigned_abs());
    while left > 0 {
        if left & 1 == 1 {
            v *= b;
        }
        b *= b;
        left >>= 1;
    }
    if n < 0 { 1.0 / v } else { v }
}

fn pow(base: f64, to: f64) -> f64 {
    if floor(to) == to && (-1e6..1e6).contains(&to) {
        return whole_power(base, to as i64);
    }
    if base == 0.0 {
        return if to > 0.0 { 0.0 } else { f64::INFINITY };
    }
    exp(to * ln(base))
}

/// Twelve digits are shown: the last few of the sixteen there are may be wrong.
pub fn write(v: f64) -> String {
    if v == 0.0 {
        return String::from("0");
    }
    let s = format!("{v:.11e}");
    let (digits, power) = s.split_once('e').unwrap_or((&s, "0"));
    let power: i32 = power.parse().unwrap_or(0);
    let tidy = |s: &str| String::from(if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { s });
    if !(-7..15).contains(&power) {
        return format!("{}e{power}", tidy(digits));
    }
    // Through the rounded digits, so that 0.1+0.2 is 0.3.
    let rounded: f64 = s.parse().unwrap_or(v);
    tidy(&format!("{rounded:.*}", (11 - power).max(0) as usize))
}

/// The sum in a question such as "what is 12*7?", if it is one.
pub fn asked(words: &str) -> Option<&str> {
    let mut s = words.trim().trim_end_matches(['?', '=', '.', ' ']);
    for lead in ["please ", "what is ", "what's ", "whats ", "how much is ", "calculate ", "compute ", "work out "] {
        if s.get(..lead.len()).is_some_and(|h| h.eq_ignore_ascii_case(lead)) {
            s = s[lead.len()..].trim_start();
        }
    }
    let parts = split(s).ok()?;
    let number = parts.iter().any(|p| matches!(p, Part::Number(_)));
    let sum = parts.iter().skip(1).any(|p| matches!(p, Part::Sign(_))) || matches!(parts.first(), Some(Part::Call(_)));
    let whole = !matches!(evaluate(s), Err(Wrong::Unfinished));
    (number && sum && whole).then_some(s)
}
