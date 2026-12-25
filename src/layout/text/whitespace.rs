use super::segment_break;
use crate::style::properties::computed::Language;

pub fn is_whitespace(ch: char) -> bool {
    match ch {
        ' ' | '\t' | '\n' | '\r' => true,
        _ => false,
    }
}

/// What is around a text whose white space is processed.
#[derive(Debug, Clone, Copy, Default)]
pub struct Context {
    /// Whether the text follows white space, which collapsible white space at its start joins.
    pub after_whitespace: bool,
    /// The last character in front of the text (and of the white space there), if it is text.
    pub before: Option<char>,
    pub lang: Language,
}

/// The first character of a text that counts for a segment break in front of it.
pub fn first_character(text: &str) -> Option<char> {
    text.chars().find(|&ch| !segment_break::is_ignorable(ch))
}

/// The last character of a text that counts for a segment break behind it.
pub fn last_character(text: &str) -> Option<char> {
    text.chars().rev().find(|&ch| !segment_break::is_ignorable(ch))
}

/// Collapses the white space of a text to single spaces, and removes segment breaks where words are
/// not separated by spaces (see [`segment_break`]). White space at the end of the text stays: what
/// follows it is not known.
///
/// https://www.w3.org/TR/css-text-3/#white-space-phase-1
pub fn transform_text(text: &mut String, context: &Context) {
    let mut collapsed = String::with_capacity(text.len());
    let mut before = context.before;
    let mut rest = text.as_str();
    while let Some(ch) = rest.chars().next() {
        if !is_whitespace(ch) {
            collapsed.push(ch);
            if !segment_break::is_ignorable(ch) {
                before = Some(ch);
            }
            rest = &rest[ch.len_utf8()..];
            continue;
        }
        let at_start = rest.len() == text.len();
        let following = rest.trim_start_matches(is_whitespace);
        let white_space = &rest[..rest.len() - following.len()];
        rest = following;
        let removed = at_start && context.after_whitespace
            || white_space.contains('\n')
                && !following.is_empty()
                && segment_break::is_removed(before, first_character(following), &context.lang);
        if !removed {
            collapsed.push(' ');
        }
    }
    *text = collapsed;
}

/// `transform_text` for `white-space: pre-line`: spaces and tabs are collapsed, and white space
/// at the start and the end of a line is removed (a space at the end of the text stays, like for
/// `transform_text`), but the new lines are kept.
/// https://www.w3.org/TR/css-text-3/#white-space-phase-1
pub fn collapse_keeping_newlines(text: &mut String, after_whitespace: bool) {
    let mut collapsed = String::with_capacity(text.len());
    // a space is written when a character follows it (and it is not at the start of a line)
    let mut pending_space = false;
    let mut at_line_start = after_whitespace;
    for ch in text.chars() {
        match ch {
            '\n' => {
                pending_space = false;
                collapsed.push('\n');
                at_line_start = true;
            }
            ' ' | '\t' | '\r' | '\u{c}' => pending_space |= !at_line_start,
            ch => {
                if pending_space {
                    collapsed.push(' ');
                    pending_space = false;
                }
                collapsed.push(ch);
                at_line_start = false;
            }
        }
    }
    if pending_space {
        collapsed.push(' ');
    }
    *text = collapsed;
}

/// Processes the white space of the text of a text node for its `white-space`.
pub fn process(text: &mut String, white_space: crate::style::properties::specified::WhiteSpace, context: &Context) {
    use crate::style::properties::specified::WhiteSpace;
    if white_space.preserves_spaces() {
        // (tabs stay: how wide one is depends on where it is on its line)
        if text.contains('\r') {
            *text = text.replace("\r\n", "\n").replace('\r', "\n");
        }
    } else if white_space == WhiteSpace::PreLine {
        if text.contains('\r') {
            *text = text.replace("\r\n", "\n");
        }
        collapse_keeping_newlines(text, context.after_whitespace);
    } else {
        transform_text(text, context);
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn pre_line_keeps_the_new_lines_and_collapses_the_rest() {
        let mut text = String::from("  a 	 b  
   c d

 e ");
        collapse_keeping_newlines(&mut text, true);
        // the spaces around the new lines go; a space at the end of the text stays
        assert_eq!(text, "a b
c d

e ");
        let mut text = String::from(" x");
        collapse_keeping_newlines(&mut text, false);
        assert_eq!(text, " x");
    }

    #[test]
    fn segment_breaks_go_with_the_white_space_around_them() {
        let process = |text: &str, before| {
            let mut text = String::from(text);
            transform_text(&mut text, &Context { before, ..Default::default() });
            text
        };
        assert_eq!(process("中 \n\t\n 文 字\na\nb", None), "中文 字 a b");
        // the break at the start follows the text in front of it, and the one at the end stays
        assert_eq!(process("\n文\n", Some('中')), "文 ");
        assert_eq!(process("\n文", Some('a')), " 文");
        // characters that cannot be seen are not next to a break
        assert_eq!(process("中\u{200E}\n \u{FE00}文", None), "中\u{200E}\u{FE00}文");
    }

    #[quickcheck]
    fn text_transform_removes_consecutive_whitespace(mut string: String) -> bool {
        transform_text(&mut string, &Context { after_whitespace: true, ..Default::default() });
        let mut last_character_was_whitespace = true;
        for ch in string.chars() {
            if is_whitespace(ch) && last_character_was_whitespace {
                return false;
            }
            last_character_was_whitespace = is_whitespace(ch);
        }
        true
    }
}
