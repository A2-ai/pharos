use std::fmt;
use std::ops::Range;

use logos::Logos;
use serde::{Deserialize, Serialize};

#[derive(Logos, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Token {
    // ATOMS -----
    // A quoted string ends on its own line. An unmatched quote, as in a verbatim
    // FORTRAN line of abbreviated code, is then an ordinary character and cannot
    // swallow the records after it.
    #[regex(r#""[^"\n]*""#)]
    #[regex(r"'[^'\n]*'")]
    QuotedString,

    #[token("(")]
    LeftParen,
    #[token(")")]
    RightParen,
    #[token(",")]
    Comma,
    #[token("=")]
    Equals,
    #[token("\n")]
    Newline,
    // Vertical tab and form feed are blank in a FORTRAN-era text file.
    #[regex(r"[ \t\r\x0B\x0C]+")]
    Whitespace,

    // Float must come before Int so logos prefers the longer match.
    #[regex(
        r"-?[0-9]+\.[0-9]*([Ee][+-]?[0-9]+)?|-?\.[0-9]+([Ee][+-]?[0-9]+)?|[0-9]+[Ee][+-]?[0-9]+"
    )]
    Float,

    #[regex(r"[+-]?(INFINITY|INFIN|INF)")]
    Infinity,

    // Plain integer
    #[regex("-?[0-9]+")]
    Int,

    // REST -----
    #[regex(r"\$[A-Za-z]+")]
    ControlRecord,

    #[regex(r";[^\n]*", allow_greedy = true)]
    Comment,

    // Catch-all: any contiguous non-whitespace, non-structural characters.
    // Handles identifiers, keywords, file paths, single characters like # or @, etc.
    #[regex(r"[^\s,;()=\n]+", priority = 1)]
    Symbol,

    /// A character no other token accepts, such as a non-breaking space. It is
    /// kept as a token so the text still round-trips, and the parser reports it.
    Unknown,
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Token::QuotedString => write!(f, "a quoted string"),
            Token::LeftParen => write!(f, "'('"),
            Token::RightParen => write!(f, "')'"),
            Token::Comma => write!(f, "','"),
            Token::Equals => write!(f, "'='"),
            Token::Newline => write!(f, "newline"),
            Token::Whitespace => write!(f, "whitespace"),
            Token::Float => write!(f, "a number"),
            Token::Infinity => write!(f, "INF"),
            Token::Int => write!(f, "an integer"),
            Token::ControlRecord => write!(f, "a control record"),
            Token::Comment => write!(f, "a comment"),
            Token::Symbol => write!(f, "a name"),
            Token::Unknown => write!(f, "an unrecognized character"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpannedToken {
    pub token: Token,
    pub span: Range<usize>,
    pub text: String,
}

pub fn lex(input: &str) -> Vec<SpannedToken> {
    let mut tokens = Vec::new();
    let mut at_line_start = true;
    for (result, span) in Token::lexer(input).spanned() {
        let text = input[span.clone()].to_string();
        let mut token = result.unwrap_or(Token::Unknown);
        // A `$` alone at the start of a line is a record header whose name is
        // missing. Elsewhere (`IGNORE=$`, a problem title) it stays a symbol.
        if at_line_start && token == Token::Symbol && text == "$" {
            token = Token::ControlRecord;
        }
        at_line_start = match token {
            Token::Newline => true,
            Token::Whitespace => at_line_start,
            _ => false,
        };
        tokens.push(SpannedToken { token, span, text });
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every code point with the Unicode `White_Space` property.
    const WHITE_SPACE: &[char] = &[
        '\u{0009}', '\u{000A}', '\u{000B}', '\u{000C}', '\u{000D}', '\u{0020}', '\u{0085}',
        '\u{00A0}', '\u{1680}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}', '\u{2004}',
        '\u{2005}', '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}', '\u{200A}', '\u{2028}',
        '\u{2029}', '\u{202F}', '\u{205F}', '\u{3000}',
    ];

    fn round_trips(input: &str) {
        let tokens = lex(input);
        let text: String = tokens.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(text, input);
        let mut end = 0;
        for t in &tokens {
            assert_eq!(t.span.start, end, "tokens of {input:?} are not contiguous");
            assert_eq!(&input[t.span.clone()], t.text);
            end = t.span.end;
        }
    }

    #[test]
    fn any_white_space_character_lexes() {
        for &c in WHITE_SPACE {
            for input in [
                format!("$THETA 1{c}2\n"),
                format!("{c}$PROBLEM x\n"),
                format!("$PK\nCL=THETA(1){c}\n"),
            ] {
                round_trips(&input);
            }
        }
    }

    #[test]
    fn vertical_tab_and_form_feed_are_whitespace() {
        let tokens = lex("$THETA 1\x0B2\x0C3");
        let kinds: Vec<_> = tokens.iter().map(|t| t.token.clone()).collect();
        assert_eq!(
            kinds,
            [
                Token::ControlRecord,
                Token::Whitespace,
                Token::Int,
                Token::Whitespace,
                Token::Int,
                Token::Whitespace,
                Token::Int,
            ]
        );
    }

    #[test]
    fn a_quoted_string_ends_at_the_end_of_its_line() {
        let tokens = lex("$DATA \"my data.csv\" 'a b'");
        let quoted: Vec<_> = tokens
            .iter()
            .filter(|t| t.token == Token::QuotedString)
            .map(|t| t.text.as_str())
            .collect();
        assert_eq!(quoted, ["\"my data.csv\"", "'a b'"]);

        for input in ["\" WRITE(*,*) 'it\n$ERROR\n", "'abc\n\"\n$THETA 1"] {
            round_trips(input);
            let tokens = lex(input);
            assert!(tokens.iter().all(|t| t.token != Token::QuotedString));
            assert!(tokens.iter().any(|t| t.token == Token::ControlRecord));
        }
    }

    #[test]
    fn a_lone_dollar_at_the_start_of_a_line_is_a_record_header() {
        let headers = |input: &str| -> Vec<String> {
            lex(input)
                .into_iter()
                .filter(|t| t.token == Token::ControlRecord)
                .map(|t| t.text)
                .collect()
        };
        assert_eq!(headers("$PK\nCL=1\n$\nY=F\n"), ["$PK", "$"]);
        assert_eq!(headers("$PK\n  $  \n"), ["$PK", "$"]);
        assert_eq!(headers("$\n"), ["$"]);
        // Not at the start of a line, or not alone.
        assert_eq!(headers("$DATA x.csv IGNORE=$\n"), ["$DATA"]);
        assert_eq!(headers("$PK\nX = $\n"), ["$PK"]);
        assert_eq!(headers("$PK\n$$\n"), ["$PK"]);
    }

    #[test]
    fn other_characters_become_unknown_tokens() {
        let tokens = lex("$THETA 1\u{00A0}2");
        let unknown: Vec<_> = tokens
            .iter()
            .filter(|t| t.token == Token::Unknown)
            .map(|t| t.text.as_str())
            .collect();
        assert_eq!(unknown, ["\u{00A0}"]);
    }
}
