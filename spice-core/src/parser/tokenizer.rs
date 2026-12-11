use std::iter::Peekable;
use std::str::Chars;

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Letter(char),
    Number(String),
    String(String),
    Equal,
    Plus,
    Minus,
    Multiply,
    Divide,
    LeftParen,
    RightParen,
    LeftBracket,
    RightBracket,
    EOL,
    EOF,
}

pub struct Tokenizer<'a> {
    chars: Peekable<Chars<'a>>,
    pos: usize,
}

impl<'a> Tokenizer<'a> {
    pub fn new(input: &'a str) -> Self {
        Self {
            chars: input.chars().peekable(),
            pos: 0,
        }
    }

    fn next_char(&mut self) -> Option<char> {
        self.pos += 1;
        self.chars.next()
    }

    fn peek_char(&mut self) -> Option<&char> {
        self.chars.peek()
    }

    pub fn skip_whitespace(&mut self) {
        while let Some(&c) = self.peek_char() {
            if c.is_whitespace() && c != '\n' {
                self.next_char();
            } else {
                break;
            }
        }
    }

    pub fn skip_comment(&mut self) {
        while let Some(c) = self.next_char() {
            if c == '\n' {
                break;
            }
        }
    }

    pub fn next_token(&mut self) -> Token {
        self.skip_whitespace();

        match self.next_char() {
            None => Token::EOF,
            Some(c) => {
                if c == '*' {
                    self.skip_comment();
                    return Token::EOL;
                }
                if c == '\n' {
                    return Token::EOL;
                }
                if c.is_alphabetic() {
                    Token::Letter(c)
                } else if c.is_numeric() || c == '.' || c == 'e' || c == 'E' {
                    let mut num = String::new();
                    num.push(c);
                    while let Some(&nc) = self.peek_char() {
                        if nc.is_numeric()
                            || nc == '.'
                            || nc == 'e'
                            || nc == 'E'
                            || nc == '-'
                            || nc == '+'
                        {
                            num.push(nc);
                            self.next_char();
                        } else {
                            break;
                        }
                    }
                    Token::Number(num)
                } else {
                    match c {
                        '=' => Token::Equal,
                        '+' => Token::Plus,
                        '-' => Token::Minus,
                        '*' => Token::Multiply,
                        '/' => Token::Divide,
                        '(' => Token::LeftParen,
                        ')' => Token::RightParen,
                        '[' => Token::LeftBracket,
                        ']' => Token::RightBracket,
                        _ => Token::String(c.to_string()),
                    }
                }
            }
        }
    }

    pub fn tokenize(&mut self) -> Vec<Token> {
        let mut tokens = Vec::new();
        loop {
            let token = self.next_token();
            tokens.push(token.clone());
            if token == Token::EOF {
                break;
            }
        }
        tokens
    }
}
