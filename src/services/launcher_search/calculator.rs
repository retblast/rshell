//! Bounded arithmetic for the launcher.

/// Evaluate an expression. An ordinary query must contain arithmetic syntax
/// before it can take precedence over application and file results.
pub fn calculate(query: &str) -> Option<String> {
    let query = query.trim();
    let explicit = query.starts_with('=');
    let expression = query.strip_prefix('=').unwrap_or(query).trim();
    if expression.len() > 160
        || (!explicit && !expression.contains(['+', '-', '*', '/', '%', '^', '(']))
    {
        return None;
    }

    let mut parser = Parser { rest: expression };
    let value = parser.expression(0)?;
    (parser.rest.trim().is_empty() && value.is_finite()).then(|| {
        if value == 0. {
            String::from("0")
        } else {
            value.to_string()
        }
    })
}

// region:    --- Support

struct Parser<'a> {
    rest: &'a str,
}

impl Parser<'_> {
    fn peek(&mut self) -> Option<char> {
        self.rest = self.rest.trim_start();
        self.rest.chars().next()
    }

    fn expression(&mut self, minimum: u8) -> Option<f64> {
        let mut left = match self.peek()? {
            '(' => {
                self.rest = &self.rest[1..];
                let value = self.expression(0)?;
                self.rest = self.rest.trim_start().strip_prefix(')')?;
                value
            }
            '+' | '-' => {
                let sign = if self.rest.starts_with('-') { -1. } else { 1. };
                self.rest = &self.rest[1..];
                sign * self.expression(5)?
            }
            _ => {
                let end = self
                    .rest
                    .bytes()
                    .take_while(|b| b.is_ascii_digit() || *b == b'.')
                    .count();
                let (number, rest) = self.rest.split_at(end);
                self.rest = rest;
                number.parse::<f64>().ok()?
            }
        };

        while let Some(operator) = self.peek() {
            let (precedence, right_minimum) = match operator {
                '+' | '-' => (1, 2),
                '*' | '/' | '%' => (3, 4),
                '^' => (5, 5),
                _ => break,
            };
            if precedence < minimum {
                break;
            }
            self.rest = &self.rest[1..];
            let right = self.expression(right_minimum)?;
            left = match operator {
                '+' => left + right,
                '-' => left - right,
                '*' => left * right,
                '/' => left / right,
                '%' => left % right,
                _ => left.powf(right),
            };
            if !left.is_finite() {
                return None;
            }
        }
        Some(left)
    }
}

// endregion: --- Support

// region:    --- Tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_services_launcher_search_calculate_precedence_and_signs() -> crate::Result<()> {
        // -- Exec & Check
        for (expression, expected) in [
            ("2 + 3 * 4", "14"),
            ("(2+3)*4", "20"),
            ("2^3^2", "512"),
            ("-2^2", "-4"),
            ("2^-3", "0.125"),
            ("=.25", "0.25"),
            ("7 % 4", "3"),
        ] {
            assert_eq!(calculate(expression).as_deref(), Some(expected));
        }
        Ok(())
    }

    #[test]
    fn test_services_launcher_search_calculate_rejects_non_arithmetic() -> crate::Result<()> {
        // -- Exec & Check
        for expression in ["42", "=1/0", "=2 ++", "firefox", "A/B", "2 + (3"] {
            assert_eq!(calculate(expression), None);
        }
        Ok(())
    }
}

// endregion: --- Tests
