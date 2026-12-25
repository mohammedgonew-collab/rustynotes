//! Grow's exact write, on a page the caller names: a line takes the words of the line
//! below it, each line is written on its own, and a line the grow empties is deleted
//! with the gap closed.
//!
//! Ranges are found the way the app finds them: the page's characters are walked once
//! and grouped into words, so a word knows the characters it is drawn from. Searching
//! the page for a word's text matches the wrong occurrence as soon as the word repeats.
//!
//! The file is an argument and the code names nothing, so this runs on a real page
//! without putting that page in the repository.
//!
//!     cargo run --example grow_write -- <pdf> <page> [line_index]

use std::path::PathBuf;

use rustynotes_core::pdf::edit::{self, DeleteMode, RunTarget};
use rustynotes_core::pdf::text::extract_page_text;
use rustynotes_core::pdf::Document;

struct Piece {
    start: usize,
    end: usize,
    text: String,
    x0: f32,
    x1: f32,
    y0: f32,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = PathBuf::from(args.next().ok_or("usage: grow_write <pdf> <page> [line]")?);
    let page: usize = args.next().ok_or("page")?.parse()?;
    let wanted: Option<usize> = args.next().map(|value| value.parse()).transpose()?;

    let doc = Document::open(&path)?;
    let report = extract_page_text(doc.pdfium_document(), page)?;
    let chars = edit::page_chars(doc.pdfium_document(), page)?;
    let pieces = words_of(&chars);
    let lines = group(&pieces);
    println!(
        "PAGE {page}: paper {}x{}pt, {} characters, {} words, {} lines",
        report.page_width,
        report.page_height,
        chars.len(),
        pieces.len(),
        lines.len()
    );
    show(&pieces, &lines);
    let before_text: Vec<String> = lines.iter().map(|line| joined(&pieces, line)).collect();

    let edge = report.page_width - 12.0;
    let start = match wanted {
        Some(line) => line,
        None => lines
            .iter()
            .position(|line| pieces[*line.last().unwrap()].x1 < edge - 20.0)
            .ok_or("no line with room to its right")?,
    };
    let Some(below) = lines.get(start + 1) else {
        return Err("no line below".into());
    };

    let left = pieces[lines[start][0]].x0;
    let width = edge - left;
    let mut taken: Vec<usize> = Vec::new();
    let mut used = pieces[*lines[start].last().unwrap()].x1 - left;
    for &word in below {
        let w = pieces[word].x1 - pieces[word].x0;
        if used + 4.0 + w > width {
            break;
        }
        used += 4.0 + w;
        taken.push(word);
    }
    if taken.is_empty() {
        return Err(format!(
            "no word of the line below fits: the line ends at {:.2} and the room ends at {:.2}",
            pieces[*lines[start].last().unwrap()].x1,
            edge
        )
        .into());
    }
    let kept: Vec<usize> = below.iter().copied().filter(|w| !taken.contains(w)).collect();
    let merged = joined(&pieces, &[&lines[start][..], &taken[..]].concat());
    println!(
        "\nGROW line {start}: takes {} of {} words from line {}\n  takes {:?}\n  line {start} becomes {:?}\n  line {} becomes {:?}",
        taken.len(),
        below.len(),
        start + 1,
        joined(&pieces, &taken),
        merged,
        start + 1,
        joined(&pieces, &kept)
    );

    /* The page's characters first: the line below, then the line that grew. Taking the
       line below out moves every character after it, so the grown line is addressed
       again afterwards from the page as it is then. */
    let under = range(&pieces, below, page);
    let above = range(&pieces, &lines[start], page);
    println!("RANGES above {above:?} under {under:?}");

    let mut bytes = if kept.is_empty() {
        let (bytes, reports) = edit::delete_ranges_mode(
            doc.pdfium_document(),
            &path,
            page,
            &[under],
            DeleteMode::CloseGap,
        )?;
        println!(
            "DELETED the emptied line: {:?}",
            reports
                .iter()
                .map(|r| (r.old_text.clone(), r.shift, r.lines_shifted, r.reason.clone()))
                .collect::<Vec<_>>()
        );
        bytes
    } else {
        let (bytes, reports) = edit::edit_ranges_with_style(
            doc.pdfium_document(),
            &path,
            page,
            &[(under, joined(&pieces, &kept))],
            edit::EditStyle::default(),
        )?;
        println!(
            "WROTE the line below: {:?}",
            reports
                .iter()
                .map(|r| (r.old_text.clone(), r.new_text.clone()))
                .collect::<Vec<_>>()
        );
        bytes
    };
    std::fs::write(&path, &bytes)?;
    drop(doc);

    let doc = Document::open(&path)?;
    let chars_now = edit::page_chars(doc.pdfium_document(), page)?;
    let pieces_now = words_of(&chars_now);
    let lines_now = group(&pieces_now);
    let row = pieces[lines[start][0]].y0;
    let target = lines_now
        .iter()
        .find(|line| (pieces_now[line[0]].y0 - row).abs() < 2.0)
        .cloned()
        .ok_or("the grown line is not where it was")?;
    let write = range(&pieces_now, &target, page);
    let (bytes, reports) = edit::edit_ranges_with_style(
        doc.pdfium_document(),
        &path,
        page,
        &[(write, merged.clone())],
        edit::EditStyle::default(),
    )?;
    println!(
        "\nWROTE the grown line: {:?}",
        reports
            .iter()
            .map(|r| (r.old_text.clone(), r.new_text.clone()))
            .collect::<Vec<_>>()
    );
    std::fs::write(&path, &bytes)?;
    drop(doc);

    let doc = Document::open(&path)?;
    let chars_after = edit::page_chars(doc.pdfium_document(), page)?;
    let pieces_after = words_of(&chars_after);
    let lines_after = group(&pieces_after);
    println!("\nAFTER: {} lines", lines_after.len());
    show(&pieces_after, &lines_after);

    let after_text: Vec<String> = lines_after
        .iter()
        .map(|line| joined(&pieces_after, line))
        .collect();
    println!("\nBEFORE {} lines, AFTER {} lines", before_text.len(), after_text.len());
    let longest = before_text.len().max(after_text.len());
    let mut moved = 0;
    for at in 0..longest {
        let was = before_text.get(at).cloned().unwrap_or_default();
        let now = after_text.get(at).cloned().unwrap_or_default();
        if was != now {
            moved += 1;
            println!("  line {at} changed");
            println!("    before: {was:?}");
            println!("    after:  {now:?}");
        }
    }
    println!("lines that changed: {moved} of {longest}");
    Ok(())
}

fn words_of(chars: &[edit::PageChar]) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut current: Option<Piece> = None;
    for ch in chars {
        let blank = ch.text.trim().is_empty() || (ch.bbox[2] - ch.bbox[0]).abs() < 0.01;
        if blank {
            if let Some(piece) = current.take() {
                pieces.push(piece);
            }
            continue;
        }
        match current.as_mut() {
            Some(piece) => {
                piece.text.push_str(&ch.text);
                piece.end = ch.index + 1;
                piece.x0 = piece.x0.min(ch.bbox[0]);
                piece.x1 = piece.x1.max(ch.bbox[2]);
            }
            None => {
                current = Some(Piece {
                    start: ch.index,
                    end: ch.index + 1,
                    text: ch.text.clone(),
                    x0: ch.bbox[0],
                    x1: ch.bbox[2],
                    y0: ch.bbox[1],
                });
            }
        }
    }
    if let Some(piece) = current.take() {
        pieces.push(piece);
    }
    pieces
}

fn range(pieces: &[Piece], line: &[usize], page: usize) -> RunTarget {
    RunTarget {
        page_index: page,
        start: pieces[line[0]].start,
        end: pieces[*line.last().unwrap()].end,
    }
}

fn joined(pieces: &[Piece], line: &[usize]) -> String {
    line.iter()
        .map(|&w| pieces[w].text.clone())
        .collect::<Vec<_>>()
        .join(" ")
}

fn group(pieces: &[Piece]) -> Vec<Vec<usize>> {
    let mut rows: Vec<(f32, Vec<usize>)> = Vec::new();
    for (index, piece) in pieces.iter().enumerate() {
        match rows.iter_mut().find(|(y, _)| (*y - piece.y0).abs() < 2.0) {
            Some((_, members)) => members.push(index),
            None => rows.push((piece.y0, vec![index])),
        }
    }
    rows.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    rows.into_iter().map(|(_, members)| members).collect()
}

fn show(pieces: &[Piece], lines: &[Vec<usize>]) {
    for (at, line) in lines.iter().enumerate() {
        println!(
            "  line {at}: y {:.2} x {:.2}..{:.2} {:?}",
            pieces[line[0]].y0,
            pieces[line[0]].x0,
            pieces[*line.last().unwrap()].x1,
            joined(pieces, line)
        );
    }
}
