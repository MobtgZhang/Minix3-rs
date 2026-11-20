//! Pattern scanning and processing language.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::{
    boxed::Box,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    ulib::exit(134)
}

fn math_trunc(x: f64) -> f64 {
    // f64 -> i64 casts truncate toward zero (saturating at the extremes).
    x as i64 as f64
}

fn math_sqrt(x: f64) -> f64 {
    if x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 || x.is_infinite() {
        return x;
    }
    // Newton-Raphson: y_{n+1} = (y_n + x/y_n) / 2
    let mut y = if x < 1.0 { 1.0 } else { x };
    let mut i = 0;
    while i < 40 {
        let next = (y + x / y) / 2.0;
        if (next - y).abs() < 1e-15 * y.abs() {
            return next;
        }
        y = next;
        i += 1;
    }
    y
}

const MATH_PI: f64 = 3.14159265358979323846;

/// Round half away from zero, built on truncation (no libm in no_std).
fn math_round(x: f64) -> f64 {
    let t = math_trunc(x);
    let frac = x - t;
    if frac > 0.5 {
        t + 1.0
    } else if frac < -0.5 {
        t - 1.0
    } else {
        t
    }
}

fn math_sin(mut x: f64) -> f64 {
    // Range-reduce into [-PI, PI] then Taylor series.
    let two_pi = 2.0 * MATH_PI;
    x -= two_pi * math_round(x / two_pi);
    let mut term = x;
    let mut sum = x;
    let x2 = x * x;
    let mut n = 1;
    while n < 15 {
        term *= -x2 / ((2 * n + 1) as f64 * (2 * n) as f64);
        sum += term;
        n += 1;
    }
    sum
}

fn math_cos(x: f64) -> f64 {
    math_sin(x + MATH_PI / 2.0)
}

#[derive(Clone)]
enum AwkValue {
    String(String),
    Number(f64),
}

impl AwkValue {
    fn as_str(&self) -> String {
        match self {
            Self::String(text) => text.clone(),
            Self::Number(number) => format!("{number}"),
        }
    }

    fn as_num(&self) -> f64 {
        match self {
            Self::String(text) => text.trim().parse().unwrap_or(0.0),
            Self::Number(number) => *number,
        }
    }

    fn is_true(&self) -> bool {
        match self {
            Self::String(text) => !text.is_empty(),
            Self::Number(number) => *number != 0.0,
        }
    }
}

#[derive(Debug)]
enum AwkExpr {
    /// String literal
    String(String),
    /// Number literal
    Number(f64),
    /// Variable reference
    Variable(String),
    /// Field reference
    Field(usize),
    /// Binary operation
    Binary(Box<AwkExpr>, AwkOp, Box<AwkExpr>),
    /// Function call
    FuncCall(String, Vec<AwkExpr>),
}

/// AWK operators
#[derive(Debug, Clone, Copy, PartialEq)]
enum AwkOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Equals,
    NotEquals,
    Less,
    Greater,
    LessEq,
    GreaterEq,
    Concat,
}

enum Pattern {
    Begin,
    End,
    All,
    Literal(String),
    Expr(AwkExpr),
}

enum Action {
    Print(Vec<AwkExpr>),
    Assign(String, AwkExpr),
}

struct Rule {
    pattern: Pattern,
    actions: Vec<Action>,
}

#[derive(Clone, PartialEq)]
enum Token {
    Name(String),
    String(String),
    Number(f64),
    Field(usize),
    LastField,
    Operator(AwkOp, u8),
    Punct(char),
}

fn identifier_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn identifier_continue(ch: char) -> bool {
    identifier_start(ch) || ch.is_ascii_digit()
}

fn tokens(script: &str) -> Result<Vec<Token>, &'static str> {
    let mut tokens = Vec::new();
    let mut chars = script.chars().peekable();
    while let Some(ch) = chars.next() {
        let token = match ch {
            '\n' | ';' => Token::Punct(';'),
            ch if ch.is_whitespace() => continue,
            ch if identifier_start(ch) => {
                let mut name = String::from(ch);
                while let Some(next) = chars.next_if(|next| identifier_continue(*next)) {
                    name.push(next);
                }
                Token::Name(name)
            }
            ch if ch.is_ascii_digit() || ch == '.' => {
                let mut number = String::from(ch);
                while let Some(next) = chars.next_if(|next| next.is_ascii_digit() || *next == '.') {
                    number.push(next);
                }
                if let Some(exponent) = chars.next_if(|next| matches!(next, 'e' | 'E')) {
                    number.push(exponent);
                    if let Some(sign) = chars.next_if(|next| matches!(next, '+' | '-')) {
                        number.push(sign);
                    }
                    while let Some(digit) = chars.next_if(char::is_ascii_digit) {
                        number.push(digit);
                    }
                }
                Token::Number(number.parse().map_err(|_| "invalid number")?)
            }
            '"' => {
                let mut text = String::new();
                loop {
                    match chars.next().ok_or("unterminated string")? {
                        '"' => break,
                        '\\' => match chars.next().ok_or("incomplete escape")? {
                            'n' => text.push('\n'),
                            'r' => text.push('\r'),
                            't' => text.push('\t'),
                            escaped @ ('"' | '\\') => text.push(escaped),
                            _ => return Err("unsupported escape"),
                        },
                        next => text.push(next),
                    }
                }
                Token::String(text)
            }
            '$' => {
                if chars.next_if_eq(&'N').is_some() {
                    if chars.next_if_eq(&'F').is_none()
                        || chars.peek().is_some_and(|next| identifier_continue(*next))
                    {
                        return Err("expected $NF or numeric field index");
                    }
                    Token::LastField
                } else {
                    let mut index = String::new();
                    while let Some(digit) = chars.next_if(char::is_ascii_digit) {
                        index.push(digit);
                    }
                    Token::Field(index.parse().map_err(|_| "invalid field index")?)
                }
            }
            '=' if chars.next_if_eq(&'=').is_some() => Token::Operator(AwkOp::Equals, 1),
            '!' if chars.next_if_eq(&'=').is_some() => Token::Operator(AwkOp::NotEquals, 1),
            '<' if chars.next_if_eq(&'=').is_some() => Token::Operator(AwkOp::LessEq, 1),
            '>' if chars.next_if_eq(&'=').is_some() => Token::Operator(AwkOp::GreaterEq, 1),
            '<' => Token::Operator(AwkOp::Less, 1),
            '>' => Token::Operator(AwkOp::Greater, 1),
            '+' => Token::Operator(AwkOp::Add, 3),
            '-' => Token::Operator(AwkOp::Sub, 3),
            '*' => Token::Operator(AwkOp::Mul, 4),
            '/' => Token::Operator(AwkOp::Div, 4),
            '%' => Token::Operator(AwkOp::Mod, 4),
            '{' | '}' | '=' | '(' | ')' | ',' => Token::Punct(ch),
            _ => return Err("unsupported token"),
        };
        tokens.push(token);
    }
    Ok(tokens)
}

struct Parser<'a> {
    tokens: &'a [Token],
    index: usize,
}

impl Parser<'_> {
    fn take(&mut self, token: &Token) -> bool {
        if self.tokens.get(self.index) == Some(token) {
            self.index += 1;
            true
        } else {
            false
        }
    }

    fn punct(&mut self, ch: char) -> bool {
        self.take(&Token::Punct(ch))
    }

    fn expect_punct(&mut self, ch: char) -> Result<(), &'static str> {
        if self.punct(ch) {
            Ok(())
        } else {
            Err("expected punctuation")
        }
    }

    fn expression(&mut self, min_precedence: u8, depth: u8) -> Result<AwkExpr, &'static str> {
        if depth >= 32 {
            return Err("expression nested too deeply");
        }
        let token = self
            .tokens
            .get(self.index)
            .ok_or("expected expression")?
            .clone();
        self.index += 1;
        let mut lhs = match token {
            Token::String(text) => AwkExpr::String(text),
            Token::Number(number) => AwkExpr::Number(number),
            Token::Field(index) => AwkExpr::Field(index),
            Token::LastField => AwkExpr::Variable("$NF".into()),
            Token::Name(name) if self.punct('(') => {
                let arguments = if self.punct(')') {
                    Vec::new()
                } else {
                    let arguments = self.expressions(depth + 1)?;
                    self.expect_punct(')')?;
                    arguments
                };
                AwkExpr::FuncCall(name, arguments)
            }
            Token::Name(name) => AwkExpr::Variable(name),
            Token::Punct('(') => {
                let expr = self.expression(0, depth + 1)?;
                self.expect_punct(')')?;
                expr
            }
            Token::Operator(AwkOp::Sub, _) => AwkExpr::Binary(
                Box::new(AwkExpr::Number(0.0)),
                AwkOp::Sub,
                Box::new(self.expression(5, depth + 1)?),
            ),
            _ => return Err("expected expression"),
        };
        let mut operators = 0;
        loop {
            let (op, precedence, consume) = match self.tokens.get(self.index) {
                Some(Token::Operator(op, precedence)) => (*op, *precedence, true),
                Some(
                    Token::Name(_)
                    | Token::String(_)
                    | Token::Number(_)
                    | Token::Field(_)
                    | Token::LastField
                    | Token::Punct('('),
                ) => (AwkOp::Concat, 2, false),
                _ => break,
            };
            if precedence < min_precedence {
                break;
            }
            operators += 1;
            if operators > 64 {
                return Err("expression too long");
            }
            self.index += usize::from(consume);
            let rhs = self.expression(precedence + 1, depth + 1)?;
            lhs = AwkExpr::Binary(Box::new(lhs), op, Box::new(rhs));
        }
        Ok(lhs)
    }

    fn expressions(&mut self, depth: u8) -> Result<Vec<AwkExpr>, &'static str> {
        let mut expressions = vec![self.expression(0, depth)?];
        while self.punct(',') {
            expressions.push(self.expression(0, depth)?);
        }
        Ok(expressions)
    }

    fn action(&mut self) -> Result<Action, &'static str> {
        let Some(Token::Name(name)) = self.tokens.get(self.index) else {
            return Err("expected print or assignment");
        };
        let name = name.clone();
        self.index += 1;
        if name == "print" {
            let expressions =
                if matches!(self.tokens.get(self.index), Some(Token::Punct(';' | '}'))) {
                    vec![AwkExpr::Field(0)]
                } else {
                    self.expressions(0)?
                };
            Ok(Action::Print(expressions))
        } else {
            self.expect_punct('=')?;
            Ok(Action::Assign(name, self.expression(0, 0)?))
        }
    }
}

fn parse_rules(script: &str) -> Result<Vec<Rule>, &'static str> {
    let script = script.trim();
    let (literal, script) = if let Some(rest) = script.strip_prefix('/') {
        let (text, remaining) = rest.split_once('/').ok_or("unterminated pattern")?;
        if text.contains(['.', '[', ']', '*', '+', '?', '^', '$', '|', '(', ')', '\\']) {
            return Err("only literal /text/ patterns are supported");
        }
        (Some(text.to_string()), remaining)
    } else {
        (None, script)
    };
    let tokens = tokens(script)?;
    let mut parser = Parser {
        tokens: &tokens,
        index: 0,
    };
    let mut rules = Vec::new();
    let mut literal = literal;
    while literal.is_some() || parser.index < tokens.len() {
        while parser.punct(';') {}
        let pattern = if let Some(text) = literal.take() {
            Pattern::Literal(text)
        } else if parser.index == tokens.len() {
            break;
        } else if parser.take(&Token::Name("BEGIN".into())) {
            Pattern::Begin
        } else if parser.take(&Token::Name("END".into())) {
            Pattern::End
        } else if tokens.get(parser.index) == Some(&Token::Punct('{')) {
            Pattern::All
        } else {
            Pattern::Expr(parser.expression(0, 0)?)
        };
        let mut actions = Vec::new();
        if parser.punct('{') {
            loop {
                while parser.punct(';') {}
                if parser.punct('}') {
                    break;
                }
                actions.push(parser.action()?);
                if parser.punct('}') {
                    break;
                }
                parser.expect_punct(';')?;
            }
        } else if matches!(pattern, Pattern::Begin | Pattern::End) {
            return Err("BEGIN and END require an action block");
        } else {
            actions.push(Action::Print(vec![AwkExpr::Field(0)]));
            if parser.index < tokens.len() && !parser.punct(';') {
                return Err("expected end of rule");
            }
        }
        rules.push(Rule { pattern, actions });
    }
    Ok(rules)
}

struct Record<'a> {
    line: &'a str,
    fields: Vec<&'a str>,
}

impl Record<'_> {
    fn field(&self, index: usize) -> AwkValue {
        let text = if index == 0 {
            self.line
        } else {
            self.fields.get(index - 1).copied().unwrap_or("")
        };
        AwkValue::String(text.into())
    }
}

struct Variables(Vec<(String, AwkValue)>);

impl Variables {
    fn new() -> Self {
        let mut vars = Self(Vec::new());
        for (name, text) in [("FS", " "), ("OFS", " "), ("ORS", "\n"), ("FILENAME", "")] {
            vars.set(name, AwkValue::String(text.into()));
        }
        for name in ["NR", "FNR"] {
            vars.set(name, AwkValue::Number(0.0));
        }
        vars
    }

    fn get(&self, name: &str) -> AwkValue {
        self.0.iter().find(|(key, _)| key == name).map_or_else(
            || AwkValue::String(String::new()),
            |(_, value)| value.clone(),
        )
    }

    fn set(&mut self, name: &str, value: AwkValue) {
        if let Some((_, entry)) = self.0.iter_mut().find(|(key, _)| key == name) {
            *entry = value;
        } else {
            self.0.push((name.into(), value));
        }
    }

    fn eval(&self, expr: &AwkExpr, record: &Record<'_>) -> Result<AwkValue, &'static str> {
        Ok(match expr {
            AwkExpr::String(text) => AwkValue::String(text.clone()),
            AwkExpr::Number(number) => AwkValue::Number(*number),
            AwkExpr::Variable(name) if name == "NF" => AwkValue::Number(record.fields.len() as f64),
            AwkExpr::Variable(name) if name == "$NF" => record.field(record.fields.len()),
            AwkExpr::Variable(name) => self.get(name),
            AwkExpr::Field(index) => record.field(*index),
            AwkExpr::FuncCall(name, arguments) => return self.call(name, arguments, record),
            AwkExpr::Binary(left, op, right) => {
                use core::cmp::Ordering;
                let left = self.eval(left, record)?;
                let right = self.eval(right, record)?;
                let left_num = left.as_num();
                let right_num = right.as_num();
                let divide = || {
                    if right_num == 0.0 {
                        Err("division by zero")
                    } else {
                        Ok(right_num)
                    }
                };
                let ordering = || {
                    if matches!(left, AwkValue::Number(_)) || matches!(right, AwkValue::Number(_)) {
                        left_num.partial_cmp(&right_num)
                    } else {
                        Some(left.as_str().cmp(&right.as_str()))
                    }
                };
                let boolean = |value| f64::from(u8::from(value));
                AwkValue::Number(match op {
                    AwkOp::Add => left_num + right_num,
                    AwkOp::Sub => left_num - right_num,
                    AwkOp::Mul => left_num * right_num,
                    AwkOp::Div => left_num / divide()?,
                    AwkOp::Mod => left_num % divide()?,
                    AwkOp::Equals => boolean(ordering() == Some(Ordering::Equal)),
                    AwkOp::NotEquals => boolean(ordering() != Some(Ordering::Equal)),
                    AwkOp::Less => boolean(ordering() == Some(Ordering::Less)),
                    AwkOp::Greater => boolean(ordering() == Some(Ordering::Greater)),
                    AwkOp::LessEq => {
                        boolean(matches!(ordering(), Some(Ordering::Less | Ordering::Equal)))
                    }
                    AwkOp::GreaterEq => boolean(matches!(
                        ordering(),
                        Some(Ordering::Greater | Ordering::Equal)
                    )),
                    AwkOp::Concat => return Ok(AwkValue::String(left.as_str() + &right.as_str())),
                })
            }
        })
    }

    fn call(
        &self,
        name: &str,
        arguments: &[AwkExpr],
        record: &Record<'_>,
    ) -> Result<AwkValue, &'static str> {
        let mut args = arguments.iter().map(|expr| self.eval(expr, record));
        let first = args.next().transpose()?;
        Ok(match name {
            "length" => AwkValue::Number(first.map_or_else(
                || record.line.chars().count(),
                |value| value.as_str().chars().count(),
            ) as f64),
            "tolower" | "toupper" => {
                let text = first.ok_or("expected a string argument")?.as_str();
                AwkValue::String(if name == "tolower" {
                    text.to_lowercase()
                } else {
                    text.to_uppercase()
                })
            }
            "index" | "match" => {
                let text = first.ok_or("expected a string argument")?.as_str();
                let search = args.next().ok_or("expected a search string")??.as_str();
                AwkValue::Number(
                    text.find(&search)
                        .map_or(0, |offset| text[..offset].chars().count() + 1)
                        as f64,
                )
            }
            "substr" => {
                let text = first.ok_or("expected a string argument")?.as_str();
                let start = args.next().ok_or("expected a start position")??.as_num() as usize;
                let count = args
                    .next()
                    .transpose()?
                    .map_or(usize::MAX, |value| value.as_num() as usize);
                AwkValue::String(
                    text.chars()
                        .skip(start.saturating_sub(1))
                        .take(count)
                        .collect(),
                )
            }
            "int" | "sin" | "cos" | "sqrt" => {
                let number = first.ok_or("expected a numeric argument")?.as_num();
                AwkValue::Number(match name {
                    "int" => math_trunc(number),
                    "sin" => math_sin(number),
                    "cos" => math_cos(number),
                    _ => math_sqrt(number),
                })
            }
            _ => return Err("unsupported function"),
        })
    }
}

#[derive(PartialEq, Eq)]
enum Phase {
    Begin,
    Input,
    End,
}

fn write_output(fd: i32, mut bytes: &[u8]) -> Result<(), &'static str> {
    while !bytes.is_empty() {
        let count = ulib::write(fd, bytes);
        if count <= 0 {
            return Err("write failed");
        }
        bytes = &bytes[count as usize..];
    }
    Ok(())
}

fn run_rules(
    rules: &[Rule],
    vars: &mut Variables,
    phase: Phase,
    record: &Record<'_>,
) -> Result<(), &'static str> {
    for rule in rules {
        let selected = match (&rule.pattern, &phase) {
            (Pattern::Begin, Phase::Begin)
            | (Pattern::End, Phase::End)
            | (Pattern::All, Phase::Input) => true,
            (Pattern::Literal(text), Phase::Input) => record.line.contains(text),
            (Pattern::Expr(expr), Phase::Input) => vars.eval(expr, record)?.is_true(),
            _ => false,
        };
        if !selected {
            continue;
        }
        for action in &rule.actions {
            match action {
                Action::Assign(name, expr) => vars.set(name, vars.eval(expr, record)?),
                Action::Print(expressions) => {
                    let mut output = String::new();
                    let separator = vars.get("OFS").as_str();
                    for (index, expr) in expressions.iter().enumerate() {
                        if index != 0 {
                            output.push_str(&separator);
                        }
                        output.push_str(&vars.eval(expr, record)?.as_str());
                    }
                    output.push_str(&vars.get("ORS").as_str());
                    write_output(1, output.as_bytes())?;
                }
            }
        }
    }
    Ok(())
}

fn process_record(rules: &[Rule], vars: &mut Variables, line: &[u8]) -> Result<(), &'static str> {
    for name in ["NR", "FNR"] {
        vars.set(name, AwkValue::Number(vars.get(name).as_num() + 1.0));
    }
    let line = String::from_utf8_lossy(line);
    let separator = vars.get("FS").as_str();
    let fields = if line.is_empty() {
        Vec::new()
    } else if separator == " " {
        line.split_whitespace().collect()
    } else if separator.is_empty() {
        let text = line.as_ref();
        text.char_indices()
            .map(|(start, ch)| &text[start..start + ch.len_utf8()])
            .collect()
    } else {
        line.split(&separator).collect()
    };
    run_rules(
        rules,
        vars,
        Phase::Input,
        &Record {
            line: &line,
            fields,
        },
    )
}

fn process_input(fd: i32, rules: &[Rule], vars: &mut Variables) -> Result<(), &'static str> {
    let mut line = Vec::new();
    let mut input = [0; 1024];
    loop {
        let count = ulib::read(fd, &mut input);
        if count < 0 {
            return Err("read failed");
        }
        if count == 0 {
            if !line.is_empty() {
                process_record(rules, vars, &line)?;
            }
            return Ok(());
        }
        for &byte in &input[..count as usize] {
            if byte == b'\n' {
                process_record(rules, vars, &line)?;
                line.clear();
            } else {
                line.push(byte);
            }
        }
    }
}

fn run(args: &[String]) -> Result<(), &'static str> {
    let mut vars = Variables::new();
    let mut args = args.iter().skip(1);
    let script = loop {
        let arg = args
            .next()
            .ok_or("usage: awk [-F separator] [-v name=value] program [file ...]")?;
        if arg == "--" {
            break args.next().ok_or("missing program")?;
        }
        if let Some(tail) = arg.strip_prefix("-F") {
            let separator = if tail.is_empty() {
                args.next().ok_or("missing separator")?
            } else {
                tail
            };
            vars.set("FS", AwkValue::String(separator.replace("\\t", "\t")));
        } else if let Some(tail) = arg.strip_prefix("-v") {
            let assignment = if tail.is_empty() {
                args.next().ok_or("missing assignment")?
            } else {
                tail
            };
            let (name, value) = assignment.split_once('=').ok_or("expected name=value")?;
            let mut chars = name.chars();
            if !chars.next().is_some_and(identifier_start) || !chars.all(identifier_continue) {
                return Err("invalid variable name");
            }
            vars.set(name, AwkValue::String(value.into()));
        } else {
            break arg;
        }
    };
    let rules = parse_rules(script)?;
    let empty = Record {
        line: "",
        fields: Vec::new(),
    };
    run_rules(&rules, &mut vars, Phase::Begin, &empty)?;
    if rules
        .iter()
        .any(|rule| !matches!(rule.pattern, Pattern::Begin))
    {
        if args.len() == 0 {
            process_input(0, &rules, &mut vars)?;
        } else {
            for path in args {
                vars.set("FILENAME", AwkValue::String(path.clone()));
                vars.set("FNR", AwkValue::Number(0.0));
                let fd = if path == "-" {
                    0
                } else {
                    ulib::open(path, ulib::oflag::RDONLY)
                };
                if fd < 0 {
                    return Err("cannot open input file");
                }
                let result = process_input(fd, &rules, &mut vars);
                if path != "-" {
                    ulib::close(fd);
                }
                result?;
            }
        }
    }
    run_rules(&rules, &mut vars, Phase::End, &empty)
}

#[no_mangle]
pub extern "C" fn main(argc: usize, argv: *const *const u8) -> i32 {
    match run(&ulib::argv_strs(argc, argv)) {
        Ok(()) => 0,
        Err(message) => {
            let _ = write_output(2, format!("awk: {message}\n").as_bytes());
            1
        }
    }
}
