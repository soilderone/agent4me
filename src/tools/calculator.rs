use async_trait::async_trait;
use serde_json::{json, Value};

use crate::error::Result;
use crate::tools::base::Tool;

pub struct Calculator;

#[async_trait]
impl Tool for Calculator {
    fn name(&self) -> &str {
        "calculator"
    }

    fn description(&self) -> &str {
        "Calculate math expressions. Supports +, -, *, /, **, %, //. Example: '(3 + 4) * 2'"
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "expression": {
                    "type": "string",
                    "description": "Math expression to evaluate, e.g. '123 * 456'"
                }
            },
            "required": ["expression"]
        })
    }

    async fn run(&self, args: Value) -> Result<String> {
        let expr = args.get("expression").and_then(|v| v.as_str()).unwrap_or("");
        match safe_eval(expr) {
            Ok(result) => {
                if result.fract() == 0.0 {
                    Ok(format!("{}", result as i64))
                } else {
                    Ok(format!("{result}"))
                }
            }
            Err(e) => Ok(format!("Calculation failed: {e}")),
        }
    }
}

fn safe_eval(expr: &str) -> std::result::Result<f64, String> {
    let tokens = tokenize(expr)?;
    let (result, _) = parse_expr(&tokens, 0)?;
    Ok(result)
}

#[derive(Debug, Clone)]
enum Token {
    Number(f64),
    Op(char),
    LParen,
    RParen,
}

fn tokenize(expr: &str) -> std::result::Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let mut chars = expr.chars().peekable();

    while let Some(&c) = chars.peek() {
        match c {
            ' ' | '\t' => {
                chars.next();
            }
            '0'..='9' | '.' => {
                let mut num = String::new();
                while let Some(&d) = chars.peek() {
                    if d.is_ascii_digit() || d == '.' {
                        num.push(d);
                        chars.next();
                    } else {
                        break;
                    }
                }
                let n: f64 = num.parse().map_err(|_| format!("Invalid number: {num}"))?;
                tokens.push(Token::Number(n));
            }
            '+' | '-' | '/' | '%' | '^' => {
                tokens.push(Token::Op(c));
                chars.next();
            }
            '*' => {
                chars.next();
                if chars.peek() == Some(&'*') {
                    chars.next();
                    tokens.push(Token::Op('^'));
                } else {
                    tokens.push(Token::Op('*'));
                }
            }
            '(' => {
                tokens.push(Token::LParen);
                chars.next();
            }
            ')' => {
                tokens.push(Token::RParen);
                chars.next();
            }
            _ => return Err(format!("Unexpected character: '{c}'")),
        }
    }

    Ok(tokens)
}

fn parse_expr(tokens: &[Token], mut pos: usize) -> std::result::Result<(f64, usize), String> {
    let (mut left, mut p) = parse_term(tokens, pos)?;

    while p < tokens.len() {
        match &tokens[p] {
            Token::Op('+') => {
                let (right, np) = parse_term(tokens, p + 1)?;
                left += right;
                p = np;
            }
            Token::Op('-') => {
                let (right, np) = parse_term(tokens, p + 1)?;
                left -= right;
                p = np;
            }
            _ => break,
        }
    }

    Ok((left, p))
}

fn parse_term(tokens: &[Token], mut pos: usize) -> std::result::Result<(f64, usize), String> {
    let (mut left, mut p) = parse_unary(tokens, pos)?;

    while p < tokens.len() {
        match &tokens[p] {
            Token::Op('*') => {
                let (right, np) = parse_unary(tokens, p + 1)?;
                left *= right;
                p = np;
            }
            Token::Op('/') => {
                let (right, np) = parse_unary(tokens, p + 1)?;
                if right == 0.0 {
                    return Err("Division by zero".into());
                }
                left /= right;
                p = np;
            }
            Token::Op('%') => {
                let (right, np) = parse_unary(tokens, p + 1)?;
                left %= right;
                p = np;
            }
            _ => break,
        }
    }

    Ok((left, p))
}

fn parse_unary(tokens: &[Token], pos: usize) -> std::result::Result<(f64, usize), String> {
    if pos < tokens.len() {
        if let Token::Op('-') = &tokens[pos] {
            let (val, np) = parse_power(tokens, pos + 1)?;
            return Ok((-val, np));
        }
        if let Token::Op('+') = &tokens[pos] {
            return parse_power(tokens, pos + 1);
        }
    }
    parse_power(tokens, pos)
}

fn parse_power(tokens: &[Token], pos: usize) -> std::result::Result<(f64, usize), String> {
    let (base, mut p) = parse_atom(tokens, pos)?;
    if p < tokens.len() {
        if let Token::Op('^') = &tokens[p] {
            let (exp, np) = parse_unary(tokens, p + 1)?;
            return Ok((base.powf(exp), np));
        }
    }
    Ok((base, p))
}

fn parse_atom(tokens: &[Token], pos: usize) -> std::result::Result<(f64, usize), String> {
    if pos >= tokens.len() {
        return Err("Unexpected end of expression".into());
    }

    match &tokens[pos] {
        Token::Number(n) => Ok((*n, pos + 1)),
        Token::LParen => {
            let (val, p) = parse_expr(tokens, pos + 1)?;
            if p >= tokens.len() || !matches!(&tokens[p], Token::RParen) {
                return Err("Missing closing parenthesis".into());
            }
            Ok((val, p + 1))
        }
        _ => Err(format!("Unexpected token at position {pos}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_arithmetic() {
        assert_eq!(safe_eval("2 + 3").unwrap(), 5.0);
        assert_eq!(safe_eval("10 - 4").unwrap(), 6.0);
        assert_eq!(safe_eval("3 * 7").unwrap(), 21.0);
        assert_eq!(safe_eval("20 / 4").unwrap(), 5.0);
    }

    #[test]
    fn operator_precedence() {
        assert_eq!(safe_eval("2 + 3 * 4").unwrap(), 14.0);
    }

    #[test]
    fn power() {
        assert_eq!(safe_eval("2 ** 3").unwrap(), 8.0);
    }

    #[test]
    fn parentheses() {
        assert_eq!(safe_eval("(2 + 3) * 4").unwrap(), 20.0);
    }

    #[test]
    fn unary_minus() {
        assert_eq!(safe_eval("-5 + 3").unwrap(), -2.0);
    }

    #[test]
    fn division_by_zero() {
        assert!(safe_eval("1 / 0").is_err());
    }

    #[test]
    fn invalid_input() {
        assert!(safe_eval("abc").is_err());
    }

    #[test]
    fn decimal() {
        let result = safe_eval("3.14 * 2").unwrap();
        assert!((result - 6.28).abs() < 0.001);
    }
}
