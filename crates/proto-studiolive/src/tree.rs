//! Zlib and UBJSON state tree of the mixer. Pure, no sockets.

use crate::wire::Value;
use anyhow::{anyhow, bail, ensure};
use std::collections::HashMap;

pub const MAX_UNPACKED_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_DEPTH: usize = 16;
pub const MAX_VALUES: usize = 200_000;
pub const MAX_PATH_BYTES: usize = 160;
pub const MAX_TEXT_BYTES: usize = 4096;

#[derive(Default)]
pub struct Tree {
    pub values: HashMap<String, Value>,
    /// Direct child names of each node path, for example `line` -> `ch1`.
    pub children: HashMap<String, Vec<String>>,
}

pub fn parse_zlib(blob: &[u8]) -> anyhow::Result<Tree> {
    let unpacked = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(blob, MAX_UNPACKED_BYTES)
        .map_err(|_| anyhow!("studiolive: state is not valid zlib"))?;
    ensure!(
        unpacked.len() <= MAX_UNPACKED_BYTES,
        "studiolive: state exceeds the size limit"
    );
    parse_ubjson(&unpacked)
}

pub fn parse_ubjson(data: &[u8]) -> anyhow::Result<Tree> {
    let mut parser = Parser {
        data,
        pos: 0,
        count: 0,
    };
    let mut tree = Tree::default();
    parser.node("", 0, &mut tree)?;
    ensure!(
        parser.pos == data.len(),
        "studiolive: state has trailing bytes"
    );
    Ok(tree)
}

struct Parser<'a> {
    data: &'a [u8],
    pos: usize,
    count: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> anyhow::Result<u8> {
        self.data
            .get(self.pos)
            .copied()
            .ok_or_else(|| anyhow!("studiolive: state ended early"))
    }

    fn byte(&mut self) -> anyhow::Result<u8> {
        let byte = self.peek()?;
        self.pos += 1;
        Ok(byte)
    }

    fn take(&mut self, len: usize) -> anyhow::Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .filter(|end| *end <= self.data.len())
            .ok_or_else(|| anyhow!("studiolive: state ended early"))?;
        let bytes = &self.data[self.pos..end];
        self.pos = end;
        Ok(bytes)
    }

    fn length(&mut self) -> anyhow::Result<usize> {
        match self.byte()? {
            b'i' => {
                let value = self.byte()? as i8;
                usize::try_from(value).map_err(|_| anyhow!("studiolive: negative length"))
            }
            b'U' => Ok(usize::from(self.byte()?)),
            b'I' => {
                let bytes = self.take(2)?;
                let value = i16::from_be_bytes([bytes[0], bytes[1]]);
                usize::try_from(value).map_err(|_| anyhow!("studiolive: negative length"))
            }
            b'l' => {
                let bytes = self.take(4)?;
                let value = i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                usize::try_from(value).map_err(|_| anyhow!("studiolive: negative length"))
            }
            b'L' => {
                let bytes = self.take(8)?;
                let value = i64::from_be_bytes([
                    bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
                ]);
                usize::try_from(value).map_err(|_| anyhow!("studiolive: negative length"))
            }
            other => bail!("studiolive: bad length marker {other:#x}"),
        }
    }

    fn text(&mut self, len: usize, limit: usize) -> anyhow::Result<String> {
        ensure!(len <= limit, "studiolive: text is too long");
        let bytes = self.take(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_string)
            .map_err(|_| anyhow!("studiolive: text is not UTF-8"))
    }

    fn key(&mut self) -> anyhow::Result<String> {
        let len = self.length()?;
        self.text(len, MAX_TEXT_BYTES)
    }

    fn node(&mut self, path: &str, depth: usize, tree: &mut Tree) -> anyhow::Result<()> {
        ensure!(depth <= MAX_DEPTH, "studiolive: state is too deep");
        ensure!(
            self.byte()? == b'{',
            "studiolive: state node is not an object"
        );
        loop {
            match self.peek()? {
                b'}' => {
                    self.pos += 1;
                    return Ok(());
                }
                b'N' => {
                    self.pos += 1;
                    continue;
                }
                _ => {}
            }
            let key = self.key()?;
            match key.as_str() {
                "children" => {
                    ensure!(
                        self.byte()? == b'{',
                        "studiolive: children is not an object"
                    );
                    loop {
                        match self.peek()? {
                            b'}' => {
                                self.pos += 1;
                                break;
                            }
                            b'N' => {
                                self.pos += 1;
                                continue;
                            }
                            _ => {}
                        }
                        let child = self.key()?;
                        let child_path = join(path, &child)?;
                        tree.children
                            .entry(path.to_string())
                            .or_default()
                            .push(child);
                        self.node(&child_path, depth + 1, tree)?;
                    }
                }
                "values" => {
                    ensure!(
                        self.byte()? == b'{',
                        "studiolive: values is not an object"
                    );
                    loop {
                        match self.peek()? {
                            b'}' => {
                                self.pos += 1;
                                break;
                            }
                            b'N' => {
                                self.pos += 1;
                                continue;
                            }
                            _ => {}
                        }
                        let leaf = self.key()?;
                        let full_path = join(path, &leaf)?;
                        if let Some(value) = self.value()? {
                            if !crate::wire::is_secret(&full_path) {
                                self.count += 1;
                                ensure!(
                                    self.count <= MAX_VALUES,
                                    "studiolive: state has too many values"
                                );
                                tree.values.insert(full_path, value);
                            }
                        }
                    }
                }
                _ => self.skip(depth + 1)?,
            }
        }
    }

    /// One scalar of `values`.
    fn value(&mut self) -> anyhow::Result<Option<Value>> {
        Ok(match self.byte()? {
            b'i' => Some(Value::Number(f64::from(self.byte()? as i8))),
            b'U' => Some(Value::Number(f64::from(self.byte()?))),
            b'I' => {
                let bytes = self.take(2)?;
                Some(Value::Number(f64::from(i16::from_be_bytes([
                    bytes[0], bytes[1],
                ]))))
            }
            b'l' => {
                let bytes = self.take(4)?;
                Some(Value::Number(f64::from(i32::from_be_bytes([
                    bytes[0], bytes[1], bytes[2], bytes[3],
                ]))))
            }
            b'L' => {
                let bytes = self.take(8)?;
                Some(Value::Number(i64::from_be_bytes([
                    bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
                ]) as f64))
            }
            b'd' => {
                let bytes = self.take(4)?;
                let value = f32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                ensure!(value.is_finite(), "studiolive: value is not finite");
                Some(Value::Number(f64::from(value)))
            }
            b'D' => {
                let bytes = self.take(8)?;
                let value = f64::from_be_bytes([
                    bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
                ]);
                ensure!(value.is_finite(), "studiolive: value is not finite");
                Some(Value::Number(value))
            }
            b'T' => Some(Value::Number(1.0)),
            b'F' => Some(Value::Number(0.0)),
            b'Z' => None,
            b'N' => None,
            b'S' => {
                let len = self.length()?;
                Some(Value::Text(self.text(len, MAX_TEXT_BYTES)?))
            }
            b'C' => Some(Value::Text(char::from(self.byte()?).to_string())),
            other => bail!("studiolive: unexpected value marker {other:#x}"),
        })
    }

    fn skip(&mut self, depth: usize) -> anyhow::Result<()> {
        ensure!(depth <= MAX_DEPTH, "studiolive: state is too deep");
        match self.byte()? {
            b'{' => loop {
                match self.peek()? {
                    b'}' => {
                        self.pos += 1;
                        return Ok(());
                    }
                    b'N' => {
                        self.pos += 1;
                    }
                    _ => {
                        let _ = self.key()?;
                        self.skip(depth + 1)?;
                    }
                }
            },
            b'[' => loop {
                match self.peek()? {
                    b']' => {
                        self.pos += 1;
                        return Ok(());
                    }
                    b'N' => {
                        self.pos += 1;
                    }
                    _ => self.skip(depth + 1)?,
                }
            },
            b'S' => {
                let len = self.length()?;
                ensure!(len <= MAX_TEXT_BYTES, "studiolive: text is too long");
                let _ = self.take(len)?;
                Ok(())
            }
            b'i' | b'U' | b'C' => {
                let _ = self.take(1)?;
                Ok(())
            }
            b'I' => {
                let _ = self.take(2)?;
                Ok(())
            }
            b'l' | b'd' => {
                let _ = self.take(4)?;
                Ok(())
            }
            b'L' | b'D' => {
                let _ = self.take(8)?;
                Ok(())
            }
            b'T' | b'F' | b'Z' | b'N' => Ok(()),
            other => bail!("studiolive: unexpected marker {other:#x}"),
        }
    }
}

fn join(path: &str, key: &str) -> anyhow::Result<String> {
    ensure!(!key.is_empty(), "studiolive: empty path segment");
    let joined = if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}/{key}")
    };
    ensure!(
        joined.len() <= MAX_PATH_BYTES,
        "studiolive: state path is too long"
    );
    Ok(joined)
}
