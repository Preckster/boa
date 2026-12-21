//! Measurement helper for issue Preckster/project-sisu#496: how long does it take to only
//! *tokenise* a piece of source, which is the least a pre-parser (one that only finds the end of a
//! function and does not build a tree) has to do. A prototype for a measurement, not for merging.

use crate::lexer::{InputElement, Lexer, TokenKind};
use boa_ast::{Punctuator, keyword::Keyword};
use boa_interner::Interner;

/// Tokenises `text` to its end and returns the number of tokens, or `None` if the lexer stopped
/// with an error (a regular expression taken for a division, for example: the choice between the
/// two is made from the previous token, without a grammar).
pub fn lex_only(text: &str, interner: &mut Interner) -> Option<u64> {
    let mut lexer = Lexer::from(text.as_bytes());
    let mut count = 0_u64;
    // Whether a `/` after the previous token starts a regular expression.
    let mut regex_allowed = true;
    // The depth of `{` at each open `${` of a template literal.
    let mut templates: Vec<u32> = Vec::new();
    let mut depth = 0_u32;
    loop {
        lexer.set_goal(if regex_allowed {
            InputElement::RegExp
        } else {
            InputElement::Div
        });
        let token = match lexer.next(interner) {
            Ok(Some(token)) => token,
            Ok(None) => return Some(count),
            Err(_) => return None,
        };
        let mut kind = token.kind().clone();
        match kind {
            TokenKind::LineTerminator => continue,
            TokenKind::Punctuator(Punctuator::OpenBlock) => depth += 1,
            TokenKind::Punctuator(Punctuator::CloseBlock) => {
                if templates.last() == Some(&depth) {
                    // The end of a substitution: the rest of the template follows.
                    match lexer.lex_template(token.start_group(), interner) {
                        Ok(rest) => {
                            kind = rest.kind().clone();
                            if matches!(kind, TokenKind::TemplateNoSubstitution(_)) {
                                templates.pop();
                            }
                        }
                        Err(_) => return None,
                    }
                } else {
                    depth = depth.saturating_sub(1);
                }
            }
            TokenKind::TemplateMiddle(_) => templates.push(depth),
            _ => {}
        }
        count += 1;
        regex_allowed = match kind {
            TokenKind::Punctuator(
                Punctuator::CloseParen
                | Punctuator::CloseBracket
                | Punctuator::CloseBlock
                | Punctuator::Inc
                | Punctuator::Dec,
            ) => false,
            TokenKind::Punctuator(_) => true,
            TokenKind::Keyword((Keyword::This | Keyword::Super, _)) => false,
            TokenKind::Keyword(_) => true,
            _ => false,
        };
    }
}
