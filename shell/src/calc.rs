//! Arithmetic for Calculator and the Shortcuts app's Calculate action: + − × ÷,
//! powers, roots, percent, factorial, parentheses, the usual functions and
//! constants. Written for people, so it takes × ÷ − as well as * / -.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Angle {
    Degrees,
    Radians,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    Syntax,
    Undefined,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Error::Syntax => "Not a sum I can read",
            Error::Undefined => "Not defined",
        })
    }
}

pub fn eval(src: &str, angle: Angle) -> Result<f64, Error> {
    let s: Vec<char> = src
        .chars()
        .map(|c| match c {
            '×' | '·' => '*',
            '÷' => '/',
            '−' | '–' => '-',
            ',' => '.',
            c => c,
        })
        .filter(|c| !c.is_whitespace())
        .collect();
    let mut p = Parser { s: &s, i: 0, angle };
    let v = p.sum()?;
    if p.i != s.len() {
        return Err(Error::Syntax);
    }
    if v.is_finite() {
        Ok(if v == 0.0 { 0.0 } else { v })
    } else {
        Err(Error::Undefined)
    }
}

/// A result as people write it: no float noise, thousands kept plain,
/// scientific notation only when very large or small.
pub fn format(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let a = v.abs();
    if !(1e-9..1e15).contains(&a) {
        let s = format!("{v:.9e}");
        let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
        let m = m.trim_end_matches('0').trim_end_matches('.');
        return format!("{m}e{e}");
    }
    let s = format!("{:.10}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

struct Parser<'a> {
    s: &'a [char],
    i: usize,
    angle: Angle,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn sum(&mut self) -> Result<f64, Error> {
        let (mut v, _) = self.product()?;
        loop {
            let add = if self.eat('+') {
                true
            } else if self.eat('-') {
                false
            } else {
                return Ok(v);
            };
            // "200 + 10%" is 220: a bare percentage is of what came before.
            let (r, pct) = self.product()?;
            let r = if pct { v * r } else { r };
            v = if add { v + r } else { v - r };
        }
    }

    /// A product, and whether it was one bare percentage ("10%").
    fn product(&mut self) -> Result<(f64, bool), Error> {
        let (mut v, mut pct) = self.percent()?;
        loop {
            if self.eat('*') {
                v *= self.percent()?.0;
            } else if self.eat('/') {
                let r = self.percent()?.0;
                if r == 0.0 {
                    return Err(Error::Undefined);
                }
                v /= r;
            } else if matches!(self.peek(), Some('(' | 'π' | 'e' | 'a'..='z' | '√')) {
                // 2π, 3(4+1), 2sin(30): multiplication without a sign.
                v *= self.percent()?.0;
            } else {
                return Ok((v, pct));
            }
            pct = false;
        }
    }

    fn percent(&mut self) -> Result<(f64, bool), Error> {
        let v = self.unary()?;
        Ok(if self.eat('%') { (v / 100.0, true) } else { (v, false) })
    }

    fn unary(&mut self) -> Result<f64, Error> {
        if self.eat('-') {
            return Ok(-self.unary()?);
        }
        if self.eat('+') {
            return self.unary();
        }
        self.power()
    }

    fn power(&mut self) -> Result<f64, Error> {
        let base = self.postfix()?;
        if self.eat('^') {
            let e = self.unary()?;
            return Ok(base.powf(e));
        }
        Ok(base)
    }

    fn postfix(&mut self) -> Result<f64, Error> {
        let mut v = self.atom()?;
        loop {
            if self.eat('!') {
                if v < 0.0 || v.fract() != 0.0 || v > 170.0 {
                    return Err(Error::Undefined);
                }
                v = (1..=v as u64).fold(1.0, |a, n| a * n as f64);
            } else if self.eat('²') {
                v *= v;
            } else if self.eat('³') {
                v = v * v * v;
            } else {
                return Ok(v);
            }
        }
    }

    fn atom(&mut self) -> Result<f64, Error> {
        if self.eat('(') {
            let v = self.sum()?;
            // Forgive a missing last ")".
            self.eat(')');
            return Ok(v);
        }
        if self.eat('π') {
            return Ok(std::f64::consts::PI);
        }
        if self.eat('√') {
            let v = self.postfix()?;
            return if v < 0.0 { Err(Error::Undefined) } else { Ok(v.sqrt()) };
        }
        if let Some(c) = self.peek() {
            if c.is_ascii_digit() || c == '.' {
                let start = self.i;
                while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
                    self.i += 1;
                }
                // 1.5e3
                if self.peek() == Some('E') {
                    self.i += 1;
                    self.eat('-');
                    while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                        self.i += 1;
                    }
                }
                let text: String = self.s[start..self.i].iter().collect();
                return text.parse().map_err(|_| Error::Syntax);
            }
            if c.is_ascii_alphabetic() {
                let start = self.i;
                while self.peek().is_some_and(|c| c.is_ascii_alphabetic() || c.is_ascii_digit()) {
                    self.i += 1;
                }
                let name: String = self.s[start..self.i].iter().collect();
                return self.function(&name);
            }
        }
        Err(Error::Syntax)
    }

    fn function(&mut self, name: &str) -> Result<f64, Error> {
        match name {
            "pi" => return Ok(std::f64::consts::PI),
            "e" => return Ok(std::f64::consts::E),
            _ => {}
        }
        let x = self.postfix()?;
        let to_rad = |x: f64| if self.angle == Angle::Degrees { x.to_radians() } else { x };
        let from_rad = |x: f64| if self.angle == Angle::Degrees { x.to_degrees() } else { x };
        let v = match name {
            "sin" => to_rad(x).sin(),
            "cos" => to_rad(x).cos(),
            "tan" => {
                let r = to_rad(x);
                if (r / std::f64::consts::FRAC_PI_2).fract().abs() < 1e-12 && (r / std::f64::consts::FRAC_PI_2) as i64 % 2 != 0 {
                    return Err(Error::Undefined);
                }
                r.tan()
            }
            "asin" => from_rad(x.asin()),
            "acos" => from_rad(x.acos()),
            "atan" => from_rad(x.atan()),
            "sinh" => x.sinh(),
            "cosh" => x.cosh(),
            "tanh" => x.tanh(),
            "ln" => x.ln(),
            "log" => x.log10(),
            "sqrt" => x.sqrt(),
            "cbrt" => x.cbrt(),
            "abs" => x.abs(),
            "exp" => x.exp(),
            _ => return Err(Error::Syntax),
        };
        // sin(180°) is 0, not 1.2e-16.
        let v = if v.abs() < 1e-12 { 0.0 } else { v };
        if v.is_nan() {
            Err(Error::Undefined)
        } else {
            Ok(v)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(s: &str) -> String {
        match eval(s, Angle::Degrees) {
            Ok(v) => format(v),
            Err(e) => format!("{e:?}"),
        }
    }

    #[test]
    fn arithmetic() {
        assert_eq!(e("12*7+3"), "87");
        assert_eq!(e("12 × 7 + 3"), "87");
        assert_eq!(e("1−3÷4"), "0.25");
        assert_eq!(e("2^10"), "1024");
        assert_eq!(e("-2^2"), "-4");
        assert_eq!(e("2(3+4)"), "14");
        assert_eq!(e("(1+2"), "3");
        assert_eq!(e("0.1+0.2"), "0.3");
        assert_eq!(e("1/0"), "Undefined");
        assert_eq!(e("2+"), "Syntax");
    }

    #[test]
    fn percent() {
        assert_eq!(e("50%"), "0.5");
        assert_eq!(e("200+10%"), "220");
        assert_eq!(e("200-25%"), "150");
        assert_eq!(e("80*25%"), "20");
    }

    #[test]
    fn functions() {
        assert_eq!(e("sin(30)"), "0.5");
        assert_eq!(e("sin(180)"), "0");
        assert_eq!(e("tan(90)"), "Undefined");
        assert_eq!(e("√16"), "4");
        assert_eq!(e("5!"), "120");
        assert_eq!(e("3²"), "9");
        assert_eq!(e("log(1000)"), "3");
        assert_eq!(e("2π"), format(2.0 * std::f64::consts::PI));
        assert_eq!(format(eval("sin(pi/2)", Angle::Radians).unwrap()), "1");
    }

    #[test]
    fn formatting() {
        assert_eq!(format(1e20), "1e20");
        assert_eq!(format(-0.0), "0");
        assert_eq!(format(1.0 / 3.0), "0.3333333333");
    }
}
