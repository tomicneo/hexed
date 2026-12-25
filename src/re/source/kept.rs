//! Keeps a breakpoint on its line when the program is built again.
use super::{Checksum, SourceFile, text::Text};
use serde::{Deserialize, Serialize};

/// A line of a file, with enough around it to know it again. Saved in the project.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub path: String,
    pub line: u32,
    /// The line and its neighbours, without the space around them.
    text: String,
    above: String,
    below: String,
    /// The same three lines can stand in a file several times: which of how many.
    nth: u32,
    of: u32,
    checksum: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Again {
    Same,
    Moved(u32),
    /// Set aside with a remark: it is not certain where the line is now.
    Lost,
}

/// Nothing if parts of the program were made from different versions.
fn sum(file: &SourceFile) -> String {
    let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect();
    let [c] = &file.checksums[..] else { return String::new() };
    match c {
        Checksum::None => String::new(),
        Checksum::Md5(b) => hex(b),
        Checksum::Sha1(b) => hex(b),
        Checksum::Sha256(b) => hex(b),
    }
}

impl Kept {
    /// `text` is that of the file, if it is the right one.
    pub fn new(file: &SourceFile, line: u32, text: Option<&Text>) -> Self {
        let mut out = Self { path: file.path.clone(), line, checksum: sum(file), ..Default::default() };
        if let Some(t) = text {
            let around = |l: u32| t.line(l).trim().to_string();
            (out.text, out.above, out.below) = (around(line), around(line.wrapping_sub(1)), around(line + 1));
            let all = out.places(t);
            out.of = all.len() as u32;
            out.nth = all.iter().take_while(|l| **l < line).count() as u32;
        }
        out
    }

    /// Lines with the same text and the same neighbours.
    fn places(&self, t: &Text) -> Vec<u32> {
        (1..=t.count()).filter(|&l| t.line(l).trim() == self.text && t.line(l - 1).trim() == self.above && t.line(l + 1).trim() == self.below).collect()
    }

    /// Where the line is in the file that the program is made from now. `text` only if it is the right one.
    pub fn again(&self, file: &SourceFile, text: Option<&Text>) -> Again {
        if !self.checksum.is_empty() && self.checksum == sum(file) {
            return Again::Same;
        }
        let Some(t) = text.filter(|_| self.of > 0) else { return Again::Lost };
        let all = self.places(t);
        let now = if all.len() == self.of as usize {
            all.get(self.nth as usize).copied()
        } else if all.is_empty() && self.text.chars().filter(|c| c.is_alphanumeric()).count() > 3 {
            // A neighbour was changed. Then the line itself has to be the only one of its kind.
            let mut same = (1..=t.count()).filter(|&l| t.line(l).trim() == self.text);
            same.next().filter(|_| same.next().is_none())
        } else {
            None
        };
        match now {
            Some(l) if l == self.line => Again::Same,
            Some(l) => Again::Moved(l),
            None => Again::Lost,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::re::source::From;

    fn text(t: &str) -> Text {
        Text::new("a.cpp", From::Yours, t.into())
    }

    #[test]
    fn a_line_is_found_again_or_given_up() {
        let file = |n: u8| SourceFile { path: "a.cpp".into(), checksums: vec![Checksum::Md5([n; 16])] };
        let old = "int f() {\n  a();\n  touch(1);\n  b();\n}\nint g() {\n  a();\n  touch(1);\n  b();\n}\nint h() {\n  only_here(3);\n}\n";
        let t = text(old);
        let k = Kept::new(&file(1), 8, Some(&t));
        let k: Kept = serde_json::from_str(&serde_json::to_string(&k).unwrap()).unwrap();
        // Not built again, or nothing is known about the text.
        assert_eq!(k.again(&file(1), None), Again::Same);
        assert_eq!(k.again(&file(2), None), Again::Lost);
        assert_eq!(k.again(&file(2), Some(&t)), Again::Same);
        // Parts of the program are from before, so only the text can tell.
        let mixed = SourceFile { checksums: [file(1), file(2)].into_iter().flat_map(|f| f.checksums).collect(), ..file(1) };
        assert_eq!((k.again(&mixed, None), k.again(&mixed, Some(&t))), (Again::Lost, Again::Same));
        // Lines were added above, and the text was indented anew. It is still the second of two.
        assert_eq!(k.again(&file(2), Some(&text(&format!("// new\n\n{}", old.replace("  ", "\t"))))), Again::Moved(10));
        // One of the twins is gone, and nobody knows which.
        assert_eq!(k.again(&file(2), Some(&text(&old.replacen("touch(1);", "touch(2);", 1)))), Again::Lost);
        // The line itself was changed.
        assert_eq!(k.again(&file(2), Some(&text(&old.replace("touch(1);", "touch(4);")))), Again::Lost);
        // A neighbour was changed, but the line is one of its kind.
        let only = Kept::new(&file(1), 12, Some(&t));
        assert_eq!(only.again(&file(2), Some(&text(&old.replace("int h() {", "\nlong h() {")))), Again::Moved(13));
        assert_eq!(only.again(&file(2), Some(&text(&old.replace("int h() {", "only_here(3);\nlong h() {")))), Again::Lost);
        // A brace is never one of its kind for certain.
        let brace = Kept::new(&file(1), 13, Some(&t));
        assert_eq!(brace.again(&file(2), Some(&text("int f() {\n  x();\n}\n"))), Again::Lost);
    }
}
