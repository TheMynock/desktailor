//! Small arithmetic for the launcher: a search that starts with `=` is a sum,
//! such as `= 2+2` or `= (3+4)*2^3`. Only numbers, brackets and the operators
//! `+ - * / % ^` are read; anything else gives no result.

/// The value of a sum as short text, or None when the text is not a valid sum
/// or the result is not a finite number.
pub fn evaluate(text: &str) -> Option<String> {
    let mut parser = Parser::new(text);
    let value = parser.sum()?;
    parser.skip_spaces();
    if !parser.at_end() || !value.is_finite() {
        return None;
    }
    Some(format_number(value))
}

/// A sum without a long tail of digits from binary rounding: 0.1 + 0.2 shows
/// as 0.3. Whole numbers show with no decimal point.
fn format_number(value: f64) -> String {
    let rounded = (value * 1e10).round() / 1e10;
    let rounded = if rounded == 0.0 { 0.0 } else { rounded };
    if rounded.fract() == 0.0 && rounded.abs() < 1e15 {
        return format!("{}", rounded as i64);
    }
    let text = format!("{rounded:.10}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    text.to_string()
}

struct Parser<'a> {
    chars: Vec<char>,
    pos: usize,
    _text: &'a str,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Parser {
            chars: text.chars().collect(),
            pos: 0,
            _text: text,
        }
    }

    fn at_end(&self) -> bool {
        self.pos >= self.chars.len()
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn skip_spaces(&mut self) {
        while matches!(self.peek(), Some(c) if c.is_whitespace()) {
            self.pos += 1;
        }
    }

    /// `sum := term (('+' | '-') term)*`
    fn sum(&mut self) -> Option<f64> {
        let mut value = self.term()?;
        loop {
            self.skip_spaces();
            match self.peek() {
                Some('+') => {
                    self.pos += 1;
                    value += self.term()?;
                }
                Some('-') => {
                    self.pos += 1;
                    value -= self.term()?;
                }
                _ => return Some(value),
            }
        }
    }

    /// `term := power (('*' | '/' | '%') power)*`
    fn term(&mut self) -> Option<f64> {
        let mut value = self.power()?;
        loop {
            self.skip_spaces();
            match self.peek() {
                Some('*') => {
                    self.pos += 1;
                    value *= self.power()?;
                }
                Some('/') => {
                    self.pos += 1;
                    let right = self.power()?;
                    if right == 0.0 {
                        return None;
                    }
                    value /= right;
                }
                Some('%') => {
                    self.pos += 1;
                    let right = self.power()?;
                    if right == 0.0 {
                        return None;
                    }
                    value %= right;
                }
                _ => return Some(value),
            }
        }
    }

    /// `power := unary ('^' power)?`, so 2^3^2 is 2^(3^2).
    fn power(&mut self) -> Option<f64> {
        let base = self.unary()?;
        self.skip_spaces();
        if self.peek() == Some('^') {
            self.pos += 1;
            let exponent = self.power()?;
            return Some(base.powf(exponent));
        }
        Some(base)
    }

    /// `unary := ('+' | '-') unary | primary`
    fn unary(&mut self) -> Option<f64> {
        self.skip_spaces();
        match self.peek() {
            Some('+') => {
                self.pos += 1;
                self.unary()
            }
            Some('-') => {
                self.pos += 1;
                Some(-self.unary()?)
            }
            _ => self.primary(),
        }
    }

    /// `primary := number | '(' sum ')'`
    fn primary(&mut self) -> Option<f64> {
        self.skip_spaces();
        match self.peek()? {
            '(' => {
                self.pos += 1;
                let value = self.sum()?;
                self.skip_spaces();
                if self.peek() != Some(')') {
                    return None;
                }
                self.pos += 1;
                Some(value)
            }
            c if c.is_ascii_digit() || c == '.' => {
                let start = self.pos;
                let mut dots = 0;
                while let Some(c) = self.peek() {
                    if c.is_ascii_digit() {
                        self.pos += 1;
                    } else if c == '.' {
                        dots += 1;
                        if dots > 1 {
                            return None;
                        }
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                let text: String = self.chars[start..self.pos].iter().collect();
                text.parse::<f64>().ok()
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calc(text: &str) -> Option<String> {
        evaluate(text)
    }

    #[test]
    fn sums_use_the_usual_order() {
        assert_eq!(calc("2+2").as_deref(), Some("4"));
        assert_eq!(calc("2+3*4").as_deref(), Some("14"));
        assert_eq!(calc("(2+3)*4").as_deref(), Some("20"));
        assert_eq!(calc("10 - 3 - 2").as_deref(), Some("5"));
        assert_eq!(calc("2^10").as_deref(), Some("1024"));
        assert_eq!(calc("2^3^2").as_deref(), Some("512"));
        assert_eq!(calc("-3.5*2").as_deref(), Some("-7"));
        assert_eq!(calc("10/4").as_deref(), Some("2.5"));
        assert_eq!(calc("10 % 3").as_deref(), Some("1"));
        assert_eq!(calc(" 1 + 2 ").as_deref(), Some("3"));
        assert_eq!(calc("0.1+0.2").as_deref(), Some("0.3"));
        assert_eq!(calc(".5*4").as_deref(), Some("2"));
    }

    #[test]
    fn bad_sums_give_no_result() {
        assert_eq!(calc(""), None);
        assert_eq!(calc("2+"), None);
        assert_eq!(calc("(2+3"), None);
        assert_eq!(calc("2 3"), None);
        assert_eq!(calc("2/0"), None);
        assert_eq!(calc("1 % 0"), None);
        assert_eq!(calc("abc"), None);
        assert_eq!(calc("1.2.3"), None);
        assert_eq!(calc("2^10000"), None);
    }
}
