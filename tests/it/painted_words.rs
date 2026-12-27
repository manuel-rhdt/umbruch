//! Documents of numbered words, to find out what is on which page.
//!
//! Every word of such a document has a background of its own color, so that the layout dump says
//! where it is: each has to be painted once, on a page.

use crate::common;

use serde_json::Value;

/// The page is 260 x 160 pixels inside of its margins, which is 10 lines.
pub const PAGE: &str = "@page{size:300px 200px;margin:20px}";
/// (everything is bold, as the words are: a line with two fonts can be higher than its `line-height`)
const STYLE: &str = "body{margin:0;font:bold 12px/16px serif}p,h4{margin:0}table{border-spacing:0;width:100%}\
                     td,th{padding:0;text-align:left}td{vertical-align:top}";

/// Where a word is painted: its left edge and its middle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Word {
    pub page: u64,
    pub x: f64,
    pub y: f64,
}

/// The word with this number.
pub fn word(number: usize) -> String {
    format!("<b style='background:#{:02x}{:02x}c8'>word</b>", number / 256, number % 256)
}

pub fn words(numbers: std::ops::Range<usize>) -> String {
    numbers.map(word).collect::<Vec<_>>().join(" ")
}

/// Lines of one word each.
pub fn lines(numbers: std::ops::Range<usize>) -> String {
    numbers.map(word).collect::<Vec<_>>().join("<br>")
}

pub struct Printed {
    pub dump: Value,
    /// The height of the pages, which `style` starts with.
    height: f64,
    pub warnings: String,
}

pub fn print(name: &str, style: &str, body: &str) -> Printed {
    let dir = common::tmp_dir(module_path!());
    let input = dir.join(format!("{name}.html"));
    std::fs::write(&input, format!("<!DOCTYPE html><html lang=en><title>t</title><style>{STYLE}{style}</style>{body}")).unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(dir.join(format!("{name}.pdf")))
        .output()
        .unwrap();
    let warnings = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{name}: {warnings}");
    let size = style.strip_prefix("@page{size:").and_then(|rest| rest.split_once("px;")).expect("the size of the pages is known").0;
    let height = size.rsplit(' ').next().unwrap().parse().unwrap();
    Printed { dump: serde_json::from_slice(&output.stdout).unwrap(), height, warnings }
}

impl Printed {
    /// The painted rectangles of a color, as `(page, x, y, width, height)`.
    pub fn rects(&self, color: [u8; 3]) -> Vec<(u64, f64, f64, f64, f64)> {
        let color = serde_json::json!([color[0], color[1], color[2], 255]);
        let number = |rect: &Value, key: &str| rect[key].as_f64().unwrap();
        self.dump["paint"]["rects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|rect| rect["color"] == color)
            .map(|rect| (rect["page"].as_u64().unwrap(), number(rect, "x"), number(rect, "y"), number(rect, "width"), number(rect, "height")))
            .collect()
    }

    /// Where the words with the numbers `0..count` are, each of which has to be painted once, on its page.
    pub fn words(&self, count: usize) -> Vec<Word> {
        assert!(!self.warnings.contains("not printed"), "{}", self.warnings);
        let mut found: Vec<Vec<Word>> = vec![vec![]; count];
        let list = |name: &str| self.dump["paint"][name].as_array().unwrap().clone();
        let number = |value: &Value| value.as_f64().unwrap();
        // (the background of a box in a line is a thick line)
        let lines = list("lines").into_iter().map(|line| {
            let word = Word { page: line["page"].as_u64().unwrap(), x: number(&line["from"][0]), y: number(&line["from"][1]) };
            (line["color"].clone(), word, number(&line["thickness"]))
        });
        let blocks = list("rects").into_iter().map(|rect| {
            let height = number(&rect["height"]);
            let word = Word { page: rect["page"].as_u64().unwrap(), x: number(&rect["x"]), y: number(&rect["y"]) + height / 2.0 };
            (rect["color"].clone(), word, height)
        });
        for (color, word, height) in lines.chain(blocks) {
            let color: Vec<usize> = color.as_array().unwrap().iter().map(|part| part.as_u64().unwrap() as usize).collect();
            let index = color[0] * 256 + color[1];
            if color[2] == 0xc8 && index < count {
                let (top, bottom) = (word.y - height / 2.0, word.y + height / 2.0);
                assert!(top >= 0.0 && bottom <= self.height, "word {index} on page {} is at {top}..{bottom} of {}", word.page, self.height);
                found[index].push(word);
            }
        }
        let wrong: Vec<(usize, &Vec<Word>)> = found.iter().enumerate().filter(|(_, at)| at.len() != 1).collect();
        assert!(wrong.is_empty(), "every word is painted once: {} are not, {:?}", wrong.len(), &wrong[..wrong.len().min(9)]);
        found.into_iter().map(|at| at[0]).collect()
    }
}

/// The numbers of the words that are on a page.
pub fn on_page(words: &[Word], page: u64) -> Vec<usize> {
    (0..words.len()).filter(|&number| words[number].page == page).collect()
}
