//! Names that are nearly what was typed: "conrtol" -> Control Panel. No UI and no Win32.

/// How many mistakes something this long may have. Shorter than 4 letters nearly everything looks alike.
fn allowed(len: usize) -> usize {
    match len {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

/// The mistakes in `typed` as the beginning of `word`: a letter that is missing, too many or another one, or two that
/// changed places. The rest of the word may still be to come.
fn mistakes(typed: &[char], word: &[char]) -> usize {
    // the row before the last one, the last one, and the one being made
    let mut before = vec![0; word.len() + 1];
    let mut last: Vec<usize> = (0..=word.len()).collect();
    for (i, &c) in typed.iter().enumerate() {
        let mut row = vec![i + 1; word.len() + 1];
        for (j, &d) in word.iter().enumerate() {
            row[j + 1] = (last[j] + (c != d) as usize).min(last[j + 1] + 1).min(row[j] + 1);
            if i > 0 && j > 0 && c == word[j - 1] && typed[i - 1] == d {
                row[j + 1] = row[j + 1].min(before[j - 1] + 1);
            }
        }
        before = std::mem::replace(&mut last, row);
    }
    last.into_iter().min().unwrap_or(typed.len())
}

fn words(s: &str) -> Vec<Vec<char>> {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.chars().collect()).collect()
}

/// None: too many mistakes. One in the first letter counts more: it is the one people get right.
fn cost(typed: &[char], word: &[char]) -> Option<usize> {
    let n = mistakes(typed, word);
    (n <= allowed(typed.len())).then(|| n * 2 + (n > 0 && typed.first() != word.first()) as usize)
}

/// How far `name` is from what was typed, the nearest first when sorted; None: something else.
pub fn distance(typed: &str, name: &str) -> Option<usize> {
    let (typed, name) = (words(typed), words(name));
    // each word typed, as the beginning of one of the name
    let each = typed.iter().map(|t| name.iter().filter_map(|w| cost(t, w)).min()).sum::<Option<usize>>();
    // as if there were no spaces: "taskmanger", "note pad"
    let all = typed.concat();
    let joined = (0..name.len()).filter_map(|i| cost(&all, &name[i..].concat())).min();
    each.into_iter().chain(joined).min().filter(|_| !all.is_empty())
}
