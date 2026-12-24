//! Arabic joining, turned into the presentation forms a font can draw.
//!
//! The page's own fonts carry no shaping rules: the handouts embed subsets with no
//! `GSUB` and no Unicode cmap, so there is nothing to ask. This module does the
//! joining itself, the way an Arabic typesetter does: each letter takes the form its
//! neighbours allow, and a lam followed by an alef becomes one glyph.
//!
//! The result is Arabic Presentation Forms-B (`U+FE70..U+FEFF`), which every Arabic
//! face carries, so the bundled font needs no shaping table either.

/// How a character joins its neighbours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    /// Joins neither side.
    None,
    /// Joins the letter before it only.
    Right,
    /// Joins both sides.
    Dual,
    /// A tatweel or zero-width joiner: joins, and is drawn itself.
    Causing,
    /// A mark: ignored when deciding forms, kept in place.
    Transparent,
}

/// One drawn glyph: the form to look up, and the letters it stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shaped {
    /// The presentation form to draw.
    pub form: char,
    /// The logical characters this glyph stands for, for the text layer.
    pub text: String,
}

/// True for the Arabic block and its presentation forms.
#[must_use]
pub fn is_arabic(c: char) -> bool {
    matches!(c as u32, 0x0600..=0x06FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

/// The joining type of `c`.
#[must_use]
pub fn join_type(c: char) -> Join {
    let cp = c as u32;
    if cp == 0x0640 || cp == 0x200D {
        return Join::Causing;
    }
    if matches!(cp, 0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06DC | 0x06DF..=0x06E4 | 0x06E7 | 0x06E8 | 0x06EA..=0x06ED) {
        return Join::Transparent;
    }
    let right = matches!(
        cp,
        0x0622..=0x0625 | 0x0627 | 0x0629 | 0x062F..=0x0632 | 0x0648 | 0x0671..=0x0673
            | 0x0675..=0x0677 | 0x0688..=0x0699 | 0x06C0 | 0x06C3 | 0x06C4..=0x06CB
            | 0x06CD | 0x06CF | 0x06D2 | 0x06D3 | 0x06D5 | 0x06EE | 0x06EF
    );
    if right {
        return Join::Right;
    }
    let dual = matches!(
        cp,
        0x0626 | 0x0628 | 0x062A..=0x062E | 0x0633..=0x063F | 0x0641..=0x0647
            | 0x0649 | 0x064A | 0x066E | 0x066F | 0x0678..=0x0687 | 0x069A..=0x06BF
            | 0x06C1 | 0x06C2 | 0x06CC | 0x06CE | 0x06D0 | 0x06D1 | 0x06FA..=0x06FC | 0x06FF
    );
    if dual {
        return Join::Dual;
    }
    Join::None
}

/// First presentation form of a letter and how many forms it has.
///
/// The forms run isolated, final, initial, medial.
fn forms(c: char) -> Option<(u32, u32)> {
    let out = match c as u32 {
        0x0621 => (0xFE80, 1),
        0x0622 => (0xFE81, 2),
        0x0623 => (0xFE83, 2),
        0x0624 => (0xFE85, 2),
        0x0625 => (0xFE87, 2),
        0x0626 => (0xFE89, 4),
        0x0627 => (0xFE8D, 2),
        0x0628 => (0xFE8F, 4),
        0x0629 => (0xFE93, 2),
        0x062A => (0xFE95, 4),
        0x062B => (0xFE99, 4),
        0x062C => (0xFE9D, 4),
        0x062D => (0xFEA1, 4),
        0x062E => (0xFEA5, 4),
        0x062F => (0xFEA9, 2),
        0x0630 => (0xFEAB, 2),
        0x0631 => (0xFEAD, 2),
        0x0632 => (0xFEAF, 2),
        0x0633 => (0xFEB1, 4),
        0x0634 => (0xFEB5, 4),
        0x0635 => (0xFEB9, 4),
        0x0636 => (0xFEBD, 4),
        0x0637 => (0xFEC1, 4),
        0x0638 => (0xFEC5, 4),
        0x0639 => (0xFEC9, 4),
        0x063A => (0xFECD, 4),
        0x0641 => (0xFED1, 4),
        0x0642 => (0xFED5, 4),
        0x0643 => (0xFED9, 4),
        0x0644 => (0xFEDD, 4),
        0x0645 => (0xFEE1, 4),
        0x0646 => (0xFEE5, 4),
        0x0647 => (0xFEE9, 4),
        0x0648 => (0xFEED, 2),
        0x0649 => (0xFEEF, 2),
        0x064A => (0xFEF1, 4),
        _ => return None,
    };
    Some(out)
}

/// Isolated and final forms of the lam-alef ligatures, by the alef that follows.
fn lam_alef(alef: char) -> Option<(u32, u32)> {
    let out = match alef as u32 {
        0x0622 => (0xFEF5, 0xFEF6),
        0x0623 => (0xFEF7, 0xFEF8),
        0x0625 => (0xFEF9, 0xFEFA),
        0x0627 => (0xFEFB, 0xFEFC),
        _ => return None,
    };
    Some(out)
}

const ISOLATED: u32 = 0;
const FINAL: u32 = 1;
const INITIAL: u32 = 2;
const MEDIAL: u32 = 3;

/// Shapes one run, in logical order.
///
/// `text` is read left to right as the text layer spells it; the result is in the
/// same order, one entry per drawn glyph.
#[must_use]
pub fn shape(text: &str) -> Vec<Shaped> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Shaped> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match join_type(c) {
            Join::Transparent => {
                out.push(Shaped { form: c, text: c.to_string() });
                i += 1;
                continue;
            }
            Join::None | Join::Causing => {
                out.push(Shaped { form: c, text: c.to_string() });
                i += 1;
                continue;
            }
            Join::Right | Join::Dual => {}
        }
        if c == '\u{0644}' {
            let mut j = i + 1;
            while j < chars.len() && join_type(chars[j]) == Join::Transparent {
                j += 1;
            }
            if let Some((iso, fin)) = chars.get(j).and_then(|a| lam_alef(*a)) {
                let joins_previous = previous_joinable(&chars, i);
                let form = if joins_previous { fin } else { iso };
                out.push(Shaped {
                    form: char::from_u32(form).unwrap_or('\u{fffd}'),
                    text: format!("\u{0644}{}", chars[j]),
                });
                for mark in &chars[i + 1..j] {
                    out.push(Shaped { form: *mark, text: mark.to_string() });
                }
                i = j + 1;
                continue;
            }
        }
        let joins_previous = previous_joinable(&chars, i);
        let joins_next = next_joinable(&chars, i);
        let form = if join_type(c) == Join::Right {
            if joins_previous { FINAL } else { ISOLATED }
        } else if joins_previous && joins_next {
            MEDIAL
        } else if joins_next {
            INITIAL
        } else if joins_previous {
            FINAL
        } else {
            ISOLATED
        };
        let Some((first, count)) = forms(c) else {
            out.push(Shaped { form: c, text: c.to_string() });
            i += 1;
            continue;
        };
        let pick = first + form.min(count - 1);
        out.push(Shaped {
            form: char::from_u32(pick).unwrap_or('\u{fffd}'),
            text: c.to_string(),
        });
        i += 1;
    }
    out
}

fn previous_joinable(chars: &[char], at: usize) -> bool {
    let mut k = at;
    while k > 0 {
        k -= 1;
        match join_type(chars[k]) {
            Join::Transparent => continue,
            Join::Dual | Join::Causing => return true,
            _ => return false,
        }
    }
    false
}

fn next_joinable(chars: &[char], at: usize) -> bool {
    let mut k = at + 1;
    while k < chars.len() {
        match join_type(chars[k]) {
            Join::Transparent => {
                k += 1;
                continue;
            }
            Join::Dual | Join::Right | Join::Causing => return true,
            _ => return false,
        }
    }
    false
}

/// Which way a stretch of the line reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    /// Arabic: read right to left, drawn back to front.
    Right,
    /// Latin letters and digits: read and drawn left to right.
    Left,
    /// A space or punctuation: belongs to whatever it sits beside.
    Neutral,
}

fn direction_of(c: char) -> Direction {
    if is_arabic(c) {
        Direction::Right
    } else if c.is_ascii_digit() || c.is_alphabetic() {
        Direction::Left
    } else {
        Direction::Neutral
    }
}

/// The glyphs in the order a PDF draws them: left to right.
///
/// Arabic runs right to left, so the shaped glyphs of an Arabic stretch go out back
/// to front, but a mark stays with the letter it belongs to.
///
/// What must not happen is the whole string being reversed. A Latin word, a number
/// or a date inside an Arabic line is read left to right and has to keep its own
/// order, which is what a page set from a word processor does; reversing the line
/// as one piece is what once wrote "most commonly" as "ylnommoc tsom" into a file.
/// So the line is split into directional runs, the runs are placed from the right,
/// and only the right-to-left runs are reversed inside.
#[must_use]
pub fn visual(text: &str) -> Vec<Shaped> {
    let shaped = shape(text);
    let mut clusters: Vec<(Direction, Vec<Shaped>)> = Vec::new();
    for glyph in shaped {
        let direction = direction_of(glyph.text.chars().next().unwrap_or(glyph.form));
        match clusters.last_mut() {
            Some((last, glyphs)) if join_type(glyph.form) == Join::Transparent && !glyphs.is_empty() => {
                glyphs.push(glyph);
            }
            _ => clusters.push((direction, vec![glyph])),
        }
    }
    /* A space or a punctuation mark carries no direction of its own: it reads with
       the stretch before it, and with the one after it only when it opens the line. */
    let mut resolved: Vec<Direction> = clusters.iter().map(|(direction, _)| *direction).collect();
    let mut carried = Direction::Right;
    for direction in resolved.iter_mut() {
        if *direction == Direction::Neutral {
            *direction = carried;
        } else {
            carried = *direction;
        }
    }
    let neutral: Vec<bool> = clusters.iter().map(|(direction, _)| *direction == Direction::Neutral).collect();
    let mut trailing = Direction::Right;
    for index in (0..resolved.len()).rev() {
        if neutral[index] {
            resolved[index] = trailing;
        }
        trailing = resolved[index];
    }
    // Runs of one direction, placed from the right edge of the line inwards.
    let mut runs: Vec<(Direction, Vec<Vec<Shaped>>)> = Vec::new();
    for (index, (_, glyphs)) in clusters.into_iter().enumerate() {
        let direction = resolved[index];
        match runs.last_mut() {
            Some((last, members)) if *last == direction => members.push(glyphs),
            _ => runs.push((direction, vec![glyphs])),
        }
    }
    runs.reverse();
    let mut out = Vec::new();
    for (direction, members) in runs {
        if direction == Direction::Right {
            members.into_iter().rev().for_each(|cluster| out.extend(cluster));
        } else {
            members.into_iter().for_each(|cluster| out.extend(cluster));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forms_of(text: &str) -> Vec<String> {
        shape(text).iter().map(|s| format!("{:04X}", s.form as u32)).collect()
    }

    #[test]
    fn a_word_takes_the_forms_harfbuzz_gives_it() {
        // Verified against HarfBuzz: the sequence renders pixel for pixel the same.
        assert_eq!(forms_of("النوتس"), ["FE8D", "FEDF", "FEE8", "FEEE", "FE97", "FEB2"]);
        assert_eq!(forms_of("المرة"), ["FE8D", "FEDF", "FEE4", "FEAE", "FE93"]);
    }

    #[test]
    fn lam_alef_becomes_one_glyph() {
        assert_eq!(forms_of("لا"), ["FEFB"]);
        assert_eq!(forms_of("لأ"), ["FEF7"]);
        assert_eq!(forms_of("لإ"), ["FEF9"]);
        assert_eq!(forms_of("لآ"), ["FEF5"]);
        // After a joining letter the ligature takes its final form.
        assert_eq!(forms_of("بلا"), ["FE91", "FEFC"]);
    }

    #[test]
    fn a_lone_letter_is_isolated_and_a_final_letter_closes() {
        assert_eq!(forms_of("ب"), ["FE8F"]);
        assert_eq!(forms_of("بب"), ["FE91", "FE90"]);
        assert_eq!(forms_of("ببب"), ["FE91", "FE92", "FE90"]);
    }

    #[test]
    fn right_joining_letters_only_join_backwards() {
        // alef joins the letter before it and nothing after it
        assert_eq!(forms_of("با"), ["FE91", "FE8E"]);
        assert_eq!(forms_of("اب"), ["FE8D", "FE8F"]);
    }

    #[test]
    fn the_drawing_order_is_right_to_left() {
        let drawn = visual("النوتس");
        let logical = shape("النوتس");
        let mut reversed: Vec<&Shaped> = logical.iter().collect();
        reversed.reverse();
        assert_eq!(drawn.iter().collect::<Vec<_>>(), reversed);
        assert_eq!(format!("{:04X}", drawn[0].form as u32), "FEB2");
    }

    #[test]
    fn a_mark_stays_with_its_letter() {
        let drawn = visual("ب\u{0651}");
        assert_eq!(drawn.len(), 2);
        assert_eq!(drawn[0].text, "\u{0628}");
        assert_eq!(drawn[1].form, '\u{0651}');
    }

    #[test]
    fn latin_and_digits_are_left_alone() {
        assert_eq!(forms_of("abc"), ["0061", "0062", "0063"]);
        assert_eq!(shape("ab").len(), 2);
        // And they are drawn in their own order, not reversed with the line.
        let drawn: String = visual("abc").iter().map(|s| s.form).collect();
        assert_eq!(drawn, "abc");
        let drawn: String = visual("2026").iter().map(|s| s.form).collect();
        assert_eq!(drawn, "2026");
    }

    #[test]
    fn a_latin_word_inside_an_arabic_line_keeps_its_own_order() {
        // "نص تجريبي most commonly" is drawn with the Latin stretch left of the Arabic
        // and in reading order: reversing the whole line is what wrote
        // "ylnommoc tsom" into a file.
        let drawn: Vec<String> = visual("نص تجريبي most commonly")
            .iter()
            .map(|s| s.form.to_string())
            .collect();
        let joined = drawn.join("");
        assert!(joined.contains("most commonly"), "drawn was {joined:?}");
        assert!(!joined.contains("ylnommoc"), "drawn was {joined:?}");
    }

    #[test]
    fn the_ligature_carries_both_letters_for_the_text_layer() {
        let shaped = shape("لا");
        assert_eq!(shaped.len(), 1);
        assert_eq!(shaped[0].text, "\u{0644}\u{0627}");
    }
}