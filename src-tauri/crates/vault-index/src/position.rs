//! Byte offset -> `{line, col, offset}` where col/offset are UTF-16 code units (SPEC a).
use crate::Loc;

pub struct LineIndex<'a> {
    text: &'a str,
    /// Byte offset of each line start.
    starts: Vec<usize>,
    /// UTF-16 offset of each line start.
    starts16: Vec<usize>,
    ascii: bool,
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

impl<'a> LineIndex<'a> {
    pub fn new(text: &'a str) -> Self {
        let ascii = text.is_ascii();
        let mut starts = vec![0];
        let mut starts16 = vec![0];
        let mut u16_acc = 0usize;
        let mut last = 0usize;
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                u16_acc += if ascii {
                    i + 1 - last
                } else {
                    utf16_len(&text[last..=i])
                };
                last = i + 1;
                starts.push(i + 1);
                starts16.push(u16_acc);
            }
        }
        LineIndex {
            text,
            starts,
            starts16,
            ascii,
        }
    }

    pub fn loc(&self, byte: usize) -> Loc {
        let byte = byte.min(self.text.len());
        let line = match self.starts.binary_search(&byte) {
            Ok(i) => i,
            Err(i) => i - 1,
        };
        let ls = self.starts[line];
        let col = if self.ascii {
            byte - ls
        } else {
            utf16_len(&self.text[ls..byte])
        };
        Loc {
            line,
            col,
            offset: self.starts16[line] + col,
        }
    }
}
