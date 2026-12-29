//! 把散落的文字排成人读的顺序：先分栏，再凑同一行，最后把因为排版折开的一段话接回去。
//! 这里的长度大多以“行高”为单位，和图片放大缩小无关。

use super::{Area, Line, Quad, Reading};

/// 转正以后的一小段文字。
#[derive(Debug, Clone)]
struct Item {
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
    text: String,
    /// text 按制表符分成几格，这里就有几项。
    cells: Vec<Cell>,
}

/// 一格文字在图上的位置。
#[derive(Debug, Clone)]
struct Cell {
    /// 由原图上的哪些框拼成。
    area: Area,
    /// 转正以后，头一行和最后一行的左、右、上、下。
    first: [f32; 4],
    last: [f32; 4],
}

impl Item {
    fn width(&self) -> f32 {
        self.x1 - self.x0
    }
    fn height(&self) -> f32 {
        self.y1 - self.y0
    }
    fn middle(&self) -> f32 {
        (self.y0 + self.y1) / 2.0
    }
    fn overlaps_vertically(&self, other: &Self) -> bool {
        self.y1.min(other.y1) - self.y0.max(other.y0) > 0.5 * self.height().min(other.height())
    }
}

pub(super) fn arrange(lines: &[Line]) -> Reading {
    let mut items = straighten(&upright(lines));
    if items.is_empty() {
        return Reading::default();
    }
    for (item, line) in items.iter_mut().zip(lines) {
        let place = [item.x0, item.x1, item.y0, item.y1];
        let area = Area { quads: vec![line.quad], vertical: is_tall(line) };
        item.cells = vec![Cell { area, first: place, last: place }];
    }
    let unit = median(items.iter().map(Item::height)).max(1.0);
    let blocks: Vec<Vec<Item>> = columns(items, unit).into_iter().map(|block| rows(block, unit)).collect();
    let paragraphs: Vec<Item> = blocks.iter().flat_map(|block| paragraphs(block, unit)).collect();
    let rows: Vec<Item> = blocks.into_iter().flatten().collect();
    let text = |items: &[Item]| items.iter().map(|item| item.text.as_str()).collect::<Vec<_>>().join("\n");
    let areas = |items: Vec<Item>| items.into_iter().flat_map(|item| item.cells).map(|cell| cell.area).collect();
    Reading {
        lines: text(&rows),
        paragraphs: text(&paragraphs),
        flows: flows(&paragraphs),
        line_areas: areas(rows),
        paragraph_areas: areas(paragraphs),
    }
}

fn median(values: impl Iterator<Item = f32>) -> f32 {
    let mut values: Vec<f32> = values.collect();
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

/// 竖排的文字从右往左读。整张图大多是竖着的行时，转成横的再排，规则就都一样了。
fn upright(lines: &[Line]) -> Vec<Line> {
    if 2 * lines.iter().filter(|line| is_tall(line)).count() <= lines.len() {
        return lines.to_vec();
    }
    lines
        .iter()
        .map(|line| {
            let [a, b, c, d] = line.quad.0;
            Line {
                quad: Quad([b, c, d, a].map(|(x, y)| (y, -x))),
                text: line.text.clone(),
            }
        })
        .collect()
}

/// 高而窄、又不止一个字，就是竖排的一行。
fn is_tall(line: &Line) -> bool {
    let [a, b, _, d] = line.quad.0;
    (d.1 - a.1) >= 1.5 * (b.0 - a.0) && line.text.chars().count() > 1
}

/// 拍歪的照片里每一行都斜着，先按整体的倾斜转正，同一行的才能对得上。
fn straighten(lines: &[Line]) -> Vec<Item> {
    let span = |Quad([a, b, _, _]): &Quad| (b.0 - a.0, b.1 - a.1);
    // 越长的行角度越准，只看较长的那一半。
    let mut wide: Vec<(f32, f32)> = lines
        .iter()
        .map(|line| span(&line.quad))
        .filter(|(dx, dy)| *dx > 0.0 && dy.abs() < *dx)
        .collect();
    wide.sort_by(|a, b| b.0.total_cmp(&a.0));
    wide.truncate(wide.len().div_ceil(2));
    let (sin, cos) = (-median(wide.iter().map(|(dx, dy)| dy.atan2(*dx)))).sin_cos();

    lines
        .iter()
        .map(|line| {
            let turned = line.quad.0.map(|(x, y)| (x * cos - y * sin, x * sin + y * cos));
            // 左右两边各取中点，转正后还略斜的行不会显得过高。
            let edge = |a: usize, b: usize, pick: fn((f32, f32)) -> f32| (pick(turned[a]) + pick(turned[b])) / 2.0;
            Item {
                x0: edge(0, 3, |point| point.0),
                x1: edge(1, 2, |point| point.0),
                y0: edge(0, 1, |point| point.1),
                y1: edge(2, 3, |point| point.1),
                text: line.text.clone(),
                cells: Vec::new(),
            }
        })
        .collect()
}

/// 按阅读顺序切成几块。并排的两栏各成一块，跨栏的标题把上下隔开。
fn columns(items: Vec<Item>, unit: f32) -> Vec<Vec<Item>> {
    let Some((left_edge, right_edge)) = gutter(&items, unit) else {
        return vec![items];
    };
    let (mut across, sides): (Vec<Item>, Vec<Item>) = items
        .into_iter()
        .partition(|item| item.x0 < left_edge && item.x1 > right_edge);
    across.sort_by(|a, b| a.middle().total_cmp(&b.middle()));

    let mut blocks = Vec::new();
    let mut rest = sides;
    let push_sides = |sides: Vec<Item>, blocks: &mut Vec<Vec<Item>>| {
        let (left, right): (Vec<Item>, Vec<Item>) = sides.into_iter().partition(|item| item.x1 <= right_edge);
        for side in [left, right] {
            if !side.is_empty() {
                blocks.extend(columns(side, unit));
            }
        }
    };
    let mut after_side = true;
    for item in across {
        let (above, below): (Vec<Item>, Vec<Item>) =
            rest.into_iter().partition(|side| side.middle() < item.middle());
        rest = below;
        if !above.is_empty() {
            push_sides(above, &mut blocks);
            after_side = true;
        }
        // 连着几行都跨栏的算一块。
        if after_side {
            blocks.push(Vec::new());
            after_side = false;
        }
        if let Some(block) = blocks.last_mut() {
            block.push(item);
        }
    }
    push_sides(rest, &mut blocks);
    blocks
}

/// 找两栏正文中间的空白。表格也有竖着的空白，但格子里的字短，不能拆开读。
fn gutter(items: &[Item], unit: f32) -> Option<(f32, f32)> {
    let left = items.iter().map(|item| item.x0).fold(f32::INFINITY, f32::min);
    let right = items.iter().map(|item| item.x1).fold(f32::NEG_INFINITY, f32::max);
    let mut narrow: Vec<&Item> = items.iter().filter(|item| item.width() <= 0.6 * (right - left)).collect();
    narrow.sort_by(|a, b| a.x0.total_cmp(&b.x0));

    let mut gaps = Vec::new();
    let mut reach = narrow.first()?.x1;
    for item in &narrow {
        if item.x0 - reach >= unit {
            gaps.push((reach, item.x0));
        }
        reach = reach.max(item.x1);
    }
    gaps.sort_by(|a, b| (b.1 - b.0).total_cmp(&(a.1 - a.0)));
    gaps.into_iter().find(|(start, end)| {
        let left: Vec<&Item> = narrow.iter().copied().filter(|item| item.x1 <= *start).collect();
        let right: Vec<&Item> = narrow.iter().copied().filter(|item| item.x0 >= *end).collect();
        let prose = |side: &[&Item]| side.len() >= 3 && median(side.iter().map(|item| item.width())) >= 8.0 * unit;
        // 聊天记录的左右气泡一上一下错开，不是并排的两栏。
        let (short, long) = if left.len() <= right.len() { (&left, &right) } else { (&right, &left) };
        let beside = short
            .iter()
            .filter(|item| long.iter().any(|other| item.overlaps_vertically(other)))
            .count();
        prose(&left) && prose(&right) && 2 * beside >= short.len()
    })
}

/// 把一块里高度对得上的拼成一行。隔得开的用制表符分开，表格贴进电子表格能对上列。
fn rows(mut items: Vec<Item>, unit: f32) -> Vec<Item> {
    items.sort_by(|a, b| a.middle().total_cmp(&b.middle()));
    let mut rows: Vec<Vec<Item>> = Vec::new();
    for item in items {
        match rows.last_mut() {
            Some(row) if row.iter().all(|other| item.overlaps_vertically(other)) => row.push(item),
            _ => rows.push(vec![item]),
        }
    }
    rows.into_iter()
        .filter_map(|mut row| {
            row.sort_by(|a, b| a.x0.total_cmp(&b.x0));
            row.into_iter().reduce(|mut joined, next| {
                // 框比字大一圈，两个框之间剩下这么点，字和字其实已经隔开一个多字宽。
                let apart = next.x0 - joined.x1 >= 0.4 * unit;
                joined.text.push(if apart { '\t' } else { ' ' });
                joined.text.push_str(&next.text);
                match (joined.cells.last_mut(), next.cells.first()) {
                    (Some(cell), Some(more)) if !apart => {
                        cell.area.quads.extend(&more.area.quads);
                        let [_, right, top, bottom] = more.first;
                        let wider = [cell.first[0], right.max(cell.first[1]), top.min(cell.first[2]), bottom.max(cell.first[3])];
                        (cell.first, cell.last) = (wider, wider);
                    }
                    _ => joined.cells.extend(next.cells),
                }
                joined.x1 = joined.x1.max(next.x1);
                joined.y0 = joined.y0.min(next.y0);
                joined.y1 = joined.y1.max(next.y1);
                joined
            })
        })
        .collect()
}

/// 判断每一行是不是接着上一行说的，是就接成一段。
fn paragraphs(rows: &[Item], unit: f32) -> Vec<Item> {
    let flowing = |row: &Item| !row.text.contains('\t');
    let right = rows
        .iter()
        .filter(|row| flowing(row))
        .map(|row| row.x1)
        .fold(f32::NEG_INFINITY, f32::max);
    let gaps = || rows.windows(2).map(|pair| pair[1].middle() - pair[0].middle());
    let pitch = median(gaps());
    // 段和段之间另外留了空，那么行距正常的地方即使刚好说完一句，也还在同一段里。
    let spaced = gaps().any(|gap| gap > 1.25 * pitch);
    // 下一行的头一个词在这一行右边已经放不下，这一行就是写满了才换的行。
    let full = |row: &Item, next: &Item| {
        let letter = next.width() / next.text.chars().count().max(1) as f32;
        right - row.x1 < (first_word(&next.text) as f32 + 1.0) * letter + 0.3 * unit
    };
    let left = rows.iter().map(|row| row.x0).fold(f32::INFINITY, f32::min);
    let ragged = (3.0 * unit).min(0.15 * (right - left));
    let even_rows = rows.iter().filter(|row| flowing(row) && right - row.x1 <= ragged).count();

    let mut result: Vec<Item> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let previous = index.checked_sub(1).map(|index| &rows[index]);
        let continues = previous.is_some_and(|previous| {
            let gap = row.middle() - previous.middle();
            let taller = previous.height().max(row.height()) / previous.height().min(row.height()).max(1.0);
            flowing(previous)
                && flowing(row)
                && full(previous, row)
                && gap <= 1.25 * pitch
                && gap <= 3.0 * unit
                && taller <= 1.3
                && row.x0 - previous.x0 <= 0.8 * unit
                && (spaced || !ends_sentence(&previous.text))
                && !starts_item(&row.text)
                // 一组长短不一的短行里，最长的那行也“写满”了。多一个旁证才接。
                && (even_rows >= 2 || clearly_unfinished(&previous.text, &row.text))
        });
        match result.last_mut() {
            Some(paragraph) if continues => {
                append(&mut paragraph.text, &row.text);
                if let (Some(cell), Some(more)) = (paragraph.cells.last_mut(), row.cells.first()) {
                    cell.area.quads.extend(&more.area.quads);
                    cell.last = more.last;
                }
            }
            _ => result.push(row.clone()),
        }
    }
    result
}

/// 界面截图和海报上，一句话旁边常有别的东西，上面按整块判断的办法接不起来。
/// 这里只看上下挨着的两格，把折开的一句话串起来。返回的每一串是各格的序号，没接上的自成一串。
fn flows(items: &[Item]) -> Vec<Vec<usize>> {
    let cells: Vec<(&str, &Cell)> = items.iter().flat_map(|item| item.text.split('\t').zip(&item.cells)).collect();
    // 从上往下，一格只接紧挨在它上面的那一格。
    let mut order: Vec<usize> = (0..cells.len()).collect();
    order.sort_by(|a, b| cells[*a].1.first[2].total_cmp(&cells[*b].1.first[2]));
    let mut chain: Vec<usize> = (0..cells.len()).collect();
    let mut taken = vec![false; cells.len()];
    let mut result: Vec<Vec<usize>> = (0..cells.len()).map(|index| vec![index]).collect();
    for index in order {
        let (text, cell) = cells[index];
        let above = (0..cells.len())
            .filter(|other| {
                let [left, right, top, _] = cells[*other].1.last;
                *other != index && top < cell.first[2] && right.min(cell.first[1]) > left.max(cell.first[0])
            })
            .max_by(|a, b| cells[*a].1.last[3].total_cmp(&cells[*b].1.last[3]));
        let Some(above) = above.filter(|above| !taken[*above]) else { continue };
        if carries_on(cells[above].0, cells[above].1, text, cell) {
            taken[above] = true;
            chain[index] = chain[above];
            let moved = std::mem::take(&mut result[index]);
            result[chain[above]].extend(moved);
        }
    }
    result.retain(|flow| !flow.is_empty());
    result
}

/// 下面这一格是不是接着上面那一格说的。
fn carries_on(above: &str, upper: &Cell, below: &str, lower: &Cell) -> bool {
    let ([left, right, top, bottom], [next_left, next_right, next_top, next_bottom]) = (upper.last, lower.first);
    let (height, next_height) = (bottom - top, next_bottom - next_top);
    let line = height.min(next_height).max(1.0);
    let gap = next_top - bottom;
    if height.max(next_height) > 1.4 * line || !(-0.5 * line..=0.9 * line).contains(&gap) {
        return false;
    }
    let flush = (next_left - left).abs() <= 0.6 * line;
    let centered = !flush && (next_left + next_right - left - right).abs() <= 1.2 * line;
    // 气泡里的竖排，几列是一段话，句号在哪都一样。整页的竖排正文太长，遇到句号就断开。
    if upper.area.vertical {
        return (next_left - left).abs() <= 1.2 * line && !(ends_sentence(above) && above.chars().count() > 60);
    }
    // 段首空两格的，下一行会往左退回去。
    let indented = (0.0..=3.0 * line).contains(&(left - next_left));
    if !(flush || centered || indented) || ends_sentence(above) || starts_item(below) {
        return false;
    }
    let width = right - left;
    // 上面这行再放一个词就会超出去，才是写满了换的行。
    let letter = (next_right - next_left) / below.chars().count().max(1) as f32;
    let full = right + (first_word(below) as f32 + 1.0) * letter + 0.3 * line >= next_right;
    if centered {
        return gap <= 0.6 * line && width >= 5.0 * line;
    }
    let several_words = above.trim().contains(' ') && above.chars().count() >= 10;
    let long = if above.ends_with(unspaced) && below.starts_with(unspaced) {
        above.chars().count() >= 10 && gap <= 0.65 * line
    } else {
        width >= 15.0 * line && gap <= 0.7 * line
    };
    full && (long || (clearly_unfinished(above, below) && (several_words || above.ends_with(unspaced))))
}

/// 不用空格分词、可以在任意一个字后面换行的文字。
fn unspaced(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x30FF | 0x31F0..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF)
        || matches!(c, '“' | '”' | '‘' | '’' | '—' | '…')
}

/// 开头那个不能拆开的词有几个字。
fn first_word(text: &str) -> usize {
    if text.starts_with(unspaced) {
        return 1;
    }
    text.chars().take_while(|c| !c.is_whitespace() && !unspaced(*c)).count()
}

fn ends_sentence(text: &str) -> bool {
    text.trim_end_matches(['"', '”', '’', '\'', '」', '』', ')', '）'])
        .ends_with(['。', '！', '？', '；', '：', '.', '!', '?', ';', ':', '…'])
}

/// 像“• ”“3. ”“（二）”这样另起一条的开头，或者代码里的“.map”“}”。
fn starts_item(text: &str) -> bool {
    let symbol = |c: char| c.is_ascii_punctuation() && !matches!(c, '"' | '\'' | '(' | '[' | '$');
    if text.starts_with(symbol) || text.starts_with(['•', '·', '●', '○', '■', '□', '▪', '◆', '※']) {
        return true;
    }
    let body = text.trim_start_matches(['(', '（']);
    let number = body
        .chars()
        .take_while(|c| c.is_ascii_digit() || "一二三四五六七八九十".contains(*c))
        .count();
    (1..=3).contains(&number) && body.chars().nth(number).is_some_and(|c| matches!(c, '.' | '、' | ')' | '）' | '．'))
        // “3.5 米”是数字，不是第 3 条。
        && !body.chars().nth(number + 1).is_some_and(|c| c.is_ascii_digit())
}

/// 单看文字就知道话没说完。
fn clearly_unfinished(previous: &str, next: &str) -> bool {
    previous.ends_with([',', '，', '、', '-']) || next.starts_with(|c: char| c.is_lowercase())
}

fn append(paragraph: &mut String, next: &str) {
    let mut tail = paragraph.chars().rev();
    let (last, before) = (tail.next().unwrap_or(' '), tail.next().unwrap_or(' '));
    let first = next.chars().next().unwrap_or(' ');
    if last == '-' && before.is_alphabetic() && first.is_lowercase() {
        // 行末断词用的连字符。
        paragraph.pop();
    } else if !(unspaced(last) || unspaced(first)) {
        paragraph.push(' ');
    }
    paragraph.push_str(next);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每个字宽 10、行高 20 的一行。
    fn line(x: f32, y: f32, text: &str) -> Line {
        let width: f32 = text.chars().map(|c| if unspaced(c) { 20.0 } else { 10.0 }).sum();
        Line {
            quad: Quad([(x, y), (x + width, y), (x + width, y + 20.0), (x, y + 20.0)]),
            text: text.into(),
        }
    }

    fn page(lines: &[(f32, f32, &str)]) -> Reading {
        arrange(&lines.iter().map(|(x, y, text)| line(*x, *y, text)).collect::<Vec<_>>())
    }

    #[test]
    fn wrapped_prose_is_joined_and_the_raw_lines_are_kept() {
        let reading = page(&[
            (0.0, 0.0, "The clerk wrote a short"),
            (0.0, 30.0, "note about the wooden"),
            (0.0, 60.0, "crates and the wea-"),
            (0.0, 90.0, "ther."),
            (0.0, 120.0, "Then he left."),
        ]);
        assert_eq!(reading.paragraphs, "The clerk wrote a short note about the wooden crates and the weather.\nThen he left.");
        assert_eq!(reading.lines.lines().count(), 5);
        // 每一段都知道自己占了图上的哪几行。
        assert_eq!(reading.line_areas.len(), 5);
        let rows: Vec<usize> = reading.paragraph_areas.iter().map(|area| area.quads.len()).collect();
        assert_eq!(rows, [4, 1]);
    }

    #[test]
    fn chinese_lines_join_without_spaces_and_an_indent_starts_a_paragraph() {
        let reading = page(&[
            (40.0, 0.0, "值班员在清晨检查了仓库，"),
            (0.0, 30.0, "温度和湿度都正常，木箱也没"),
            (0.0, 60.0, "有受潮"),
            (40.0, 90.0, "下午又下了一场雨"),
        ]);
        assert_eq!(
            reading.paragraphs,
            "值班员在清晨检查了仓库，温度和湿度都正常，木箱也没有受潮\n下午又下了一场雨"
        );
    }

    #[test]
    fn separate_entries_stay_on_their_own_lines() {
        let menu = [(0.0, 0.0, "打开文件"), (0.0, 30.0, "导出为表格文件"), (0.0, 60.0, "退出")];
        assert_eq!(page(&menu).paragraphs, "打开文件\n导出为表格文件\n退出");
        let list = [
            (0.0, 0.0, "1. bring the signed form"),
            (0.0, 30.0, "2. ask for the grey box"),
            (0.0, 60.0, "3. check the seal twice"),
        ];
        assert_eq!(page(&list).paragraphs.lines().count(), 3);
        let code = [
            (0.0, 0.0, "fn total(items: &[Item]) {"),
            (40.0, 30.0, "items.iter()"),
            (80.0, 60.0, ".map(|item| item.price * item.count)"),
            (80.0, 90.0, ".sum()"),
            (0.0, 120.0, "}"),
        ];
        assert_eq!(page(&code).paragraphs.lines().count(), 5);
    }

    #[test]
    fn a_sentence_beside_a_menu_is_strung_together() {
        let reading = page(&[
            (0.0, 0.0, "Overview"),
            (300.0, 2.0, "Every crate that arrives here is listed, and"),
            (0.0, 40.0, "Shipments"),
            (300.0, 26.0, "any damage is reported within two hours."),
            (300.0, 70.0, "Export list"),
        ]);
        let cells: Vec<&str> = reading.paragraphs.split(['\n', '\t']).collect();
        let strung: Vec<Vec<&str>> =
            reading.flows.iter().filter(|flow| flow.len() > 1).map(|flow| flow.iter().map(|at| cells[*at]).collect()).collect();
        assert_eq!(strung, [["Every crate that arrives here is listed, and", "any damage is reported within two hours."]]);
        // 每一格都在，而且只出现一次。
        let mut all: Vec<usize> = reading.flows.concat();
        all.sort_unstable();
        assert_eq!(all, (0..cells.len()).collect::<Vec<_>>());
    }

    #[test]
    fn menus_and_tables_are_not_strung_together() {
        for lines in [
            vec![(0.0, 0.0, "open file"), (0.0, 26.0, "export list"), (0.0, 52.0, "quit")],
            vec![(0.0, 0.0, "main.rs"), (0.0, 26.0, "mod.rs"), (0.0, 52.0, "layout.rs")],
            vec![(0.0, 0.0, "木质托盘"), (0.0, 30.0, "防水胶带"), (0.0, 60.0, "安全手套")],
            vec![(0.0, 0.0, "1. bring the signed form"), (0.0, 26.0, "2. ask for the grey box")],
        ] {
            assert!(page(&lines).flows.iter().all(|flow| flow.len() == 1), "{lines:?}");
        }
    }

    #[test]
    fn the_columns_of_a_speech_bubble_are_one_piece() {
        let column = |x: f32, height: f32, text: &str| Line {
            quad: Quad([(x, 0.0), (x + 20.0, 0.0), (x + 20.0, height), (x, height)]),
            text: text.into(),
        };
        let bubble = [column(64.0, 160.0, "今夜は明かりが"), column(34.0, 160.0, "消えている。"), column(4.0, 100.0, "だれか来て")];
        assert_eq!(arrange(&bubble).flows.iter().map(Vec::len).max(), Some(arrange(&bubble).paragraph_areas.len()));
    }

    #[test]
    fn table_cells_share_a_row_and_are_split_by_tabs() {
        let reading = page(&[
            (300.0, 2.0, "数量"),
            (350.0, 1.0, "单价"),
            (0.0, 0.0, "品名"),
            (0.0, 40.0, "木质托盘"),
            (300.0, 41.0, "3"),
            (0.0, 80.0, "防水胶带"),
            (300.0, 79.0, "40"),
        ]);
        assert_eq!(reading.paragraphs, "品名\t数量\t单价\n木质托盘\t3\n防水胶带\t40");
        // 每一格各有各的位置，顺序和文字一致。
        let left: Vec<f32> = reading.paragraph_areas.iter().map(|area| area.quads[0].0[0].0).collect();
        assert_eq!(left, [0.0, 300.0, 350.0, 0.0, 300.0, 0.0, 300.0]);
    }

    #[test]
    fn a_heading_across_two_columns_comes_before_both() {
        let left = ["left column line one", "left column line two", "left column line six"];
        let right = ["right side line one", "right side line two", "right side line six"];
        let mut lines = vec![(0.0, 0.0, "A heading that runs across both of the columns")];
        for index in 0..3 {
            let y = 40.0 + 30.0 * index as f32;
            lines.push((260.0, y, right[index]));
            lines.push((0.0, y, left[index]));
        }
        let reading = page(&lines);
        let expected: Vec<&str> = std::iter::once(lines[0].2).chain(left).chain(right).collect();
        assert_eq!(reading.lines, expected.join("\n"));
    }

    #[test]
    fn vertical_writing_is_read_from_right_to_left() {
        let column = |x: f32, text: &str| Line {
            quad: Quad([(x, 0.0), (x + 20.0, 0.0), (x + 20.0, 200.0), (x, 200.0)]),
            text: text.into(),
        };
        let reading = arrange(&[column(0.0, "風は北から吹いていた。"), column(40.0, "灯台守は日誌を開いた。")]);
        assert_eq!(reading.lines, "灯台守は日誌を開いた。\n風は北から吹いていた。");
        // 位置照原图记，不跟着转。
        assert_eq!(reading.line_areas[0].quads[0].0[0], (40.0, 0.0));
        assert!(reading.line_areas[0].vertical);
    }

    #[test]
    fn a_tilted_photo_still_pairs_up_its_rows() {
        let (sin, cos) = 6f32.to_radians().sin_cos();
        let tilt = |mut line: Line| {
            line.quad = Quad(line.quad.0.map(|(x, y)| (x * cos - y * sin, x * sin + y * cos)));
            line
        };
        let lines: Vec<Line> = [(0.0, 0.0, "品名和规格"), (500.0, 0.0, "合计"), (0.0, 40.0, "蓝色的纸箱"), (500.0, 40.0, "54")]
            .into_iter()
            .map(|(x, y, text)| tilt(line(x, y, text)))
            .collect();
        assert_eq!(arrange(&lines).lines, "品名和规格\t合计\n蓝色的纸箱\t54");
    }
}
