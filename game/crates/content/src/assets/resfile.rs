//! Writing a BFRES 10 of skeletal animations: its header, its dictionaries, its string pool and its relocation table.
//! What goes between them is the caller's: `mod anim`'s sampled glTF (`modtool`), or clips copied from the player's own
//! game files ([`super::clips`]).

use std::collections::HashMap;

/// Bit `i` of a key: bit `i % 8` of its byte `len - 1 - i / 8` (0 past its start).
fn key_bit(key: &[u8], i: i32) -> u8 {
    let at = key.len() as i64 - 1 - i64::from(i >> 3);
    usize::try_from(at).ok().and_then(|a| key.get(a)).map_or(0, |b| (b >> (i & 7)) & 1)
}

fn first_diff(a: &[u8], b: &[u8]) -> i32 {
    let n = a.len().max(b.len()) * 8;
    (0..n as i32).find(|&i| key_bit(a, i) != key_bit(b, i)).unwrap_or(-1)
}

/// A node of a dictionary's radix tree (`nn::util::ResDic`): the bit it tests, its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Node {
    bit: i32,
    left: u16,
    right: u16,
}

/// The nodes of a dictionary of names (node 0 the root, node k + 1 name k).
fn res_dic(names: &[&str]) -> Result<Vec<Node>, String> {
    let mut nodes = vec![Node { bit: -1, left: 0, right: 0 }];
    let mut keys: Vec<&[u8]> = vec![b""];
    let node_no = |n: usize| u16::try_from(n).map_err(|_| "too many names for a dictionary".to_string());
    for (k, name) in names.iter().enumerate() {
        let key = name.as_bytes();
        if names[..k].contains(name) {
            return Err(format!("the name {name} is in the dictionary twice"));
        }
        let child = |nodes: &[Node], n: usize| -> usize {
            let nd = nodes[n];
            usize::from(if n == 0 || key_bit(key, nd.bit) == 0 { nd.left } else { nd.right })
        };
        let (mut prev, mut cur) = (0usize, usize::from(nodes[0].left));
        while nodes[cur].bit > nodes[prev].bit {
            prev = cur;
            cur = child(&nodes, cur);
        }
        let bit = first_diff(keys[cur], key);
        let (mut prev, mut cur) = (0usize, usize::from(nodes[0].left));
        while nodes[cur].bit > nodes[prev].bit && nodes[cur].bit < bit {
            prev = cur;
            cur = child(&nodes, cur);
        }
        let me = node_no(nodes.len())?;
        let cur16 = node_no(cur)?;
        nodes.push(if key_bit(key, bit) == 1 {
            Node { bit, left: cur16, right: me }
        } else {
            Node { bit, left: me, right: cur16 }
        });
        keys.push(key);
        if prev == 0 {
            nodes[0].left = me;
        } else if key_bit(key, nodes[prev].bit) == 1 {
            nodes[prev].right = me;
        } else {
            nodes[prev].left = me;
        }
    }
    Ok(nodes)
}

fn u32_of(n: usize) -> Result<u32, String> {
    u32::try_from(n).map_err(|_| "the animation file is past 4 GiB".to_string())
}

/// The file being written: its bytes, the pointers the relocation table lists, the names to put in the pool.
#[derive(Debug)]
pub struct Writer {
    b: Vec<u8>,
    ptrs: Vec<usize>,
    names: Vec<(usize, String)>,
}

impl Writer {
    /// A file of that name, its header alone.
    #[must_use]
    pub fn new(name: &str) -> Writer {
        let mut w = Writer { b: Vec::new(), ptrs: Vec::new(), names: Vec::new() };
        w.alloc(0xf0, 8);
        w.put(0, b"FRES    ");
        w.u32(8, 0x000a_0400);
        w.u16(0xc, 0xfeff);
        w.b[0xe] = 3;
        w.str(0x20, name);
        w
    }

    /// `k` zero bytes at the next multiple of `align`: where they are.
    pub fn alloc(&mut self, k: usize, align: usize) -> usize {
        let at = self.b.len().next_multiple_of(align);
        self.b.resize(at + k, 0);
        at
    }

    /// `bytes` at `at`, which is allocated.
    pub fn put(&mut self, at: usize, bytes: &[u8]) {
        self.b[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// A u16 at `at`.
    pub fn u16(&mut self, at: usize, v: u16) {
        self.put(at, &v.to_le_bytes());
    }

    /// A u32 at `at`.
    pub fn u32(&mut self, at: usize, v: u32) {
        self.put(at, &v.to_le_bytes());
    }

    /// A pointer at `at` to `v`, relocated as the file is loaded.
    pub fn ptr(&mut self, at: usize, v: usize) {
        self.put(at, &(v as u64).to_le_bytes());
        self.ptrs.push(at);
    }

    /// A pointer at `at` to the name `s`, which goes into the pool once.
    pub fn str(&mut self, at: usize, s: &str) {
        self.names.push((at, s.to_owned()));
        self.ptrs.push(at);
    }

    /// The array of `count` animations, 0x50 bytes each, named by the header: where it is.
    pub fn animations(&mut self, count: u16) -> usize {
        let at = self.alloc(0x50 * usize::from(count), 8);
        self.ptr(0x58, at);
        self.u16(0xe2, count);
        at
    }

    /// Fewer animations than were asked for: the array's first `count`.
    pub fn set_animations(&mut self, count: u16) {
        self.u16(0xe2, count);
    }

    /// The bytes written so far.
    #[must_use]
    #[expect(clippy::len_without_is_empty, reason = "never empty: the header is there from the start")]
    pub fn len(&self) -> usize {
        self.b.len()
    }

    /// A dictionary of names (a BFRES's have no magic): where it is.
    fn dic(&mut self, names: &[&str]) -> Result<usize, String> {
        let nodes = res_dic(names)?;
        let dic = self.alloc(8 + 16 * nodes.len(), 8);
        self.u32(dic + 4, u32_of(names.len())?);
        for (i, nd) in nodes.iter().enumerate() {
            self.put(dic + 8 + 16 * i, &nd.bit.to_le_bytes());
            self.u16(dic + 12 + 16 * i, nd.left);
            self.u16(dic + 14 + 16 * i, nd.right);
            self.str(dic + 16 + 16 * i, if i == 0 { "" } else { names[i - 1] });
        }
        Ok(dic)
    }

    /// An empty file embedded under that name, as the game's animation files with events have one (`super::clips`).
    pub fn embed_empty(&mut self, name: &str) -> Result<(), String> {
        let at = self.alloc(16, 8);
        self.ptr(0xb8, at);
        // (its data's pointer, to nothing: relocated all the same, as the game's own are)
        self.ptrs.push(at);
        let dic = self.dic(&[name])?;
        self.ptr(0xc0, dic);
        self.u16(0xec, 1);
        Ok(())
    }

    /// The file: the dictionary of its animations (`anims`, in the array's order), the string pool and the relocation
    /// table after what was written; `name` is the one given to [`Writer::new`].
    pub fn finish(mut self, name: &str, anims: &[&str]) -> Result<Vec<u8>, String> {
        let dic = self.dic(anims)?;
        self.ptr(0x60, dic);
        // the string pool: an empty string in its count's padding, then each name once
        let pool = self.alloc(0x18, 8);
        self.put(pool, b"_STR");
        let refs = std::mem::take(&mut self.names);
        let mut strings: HashMap<&str, usize> = HashMap::from([("", pool + 0x14)]);
        for (_, s) in &refs {
            if strings.contains_key(s.as_str()) {
                continue;
            }
            let at = self.alloc(2 + s.len() + 1, 2);
            self.u16(at, u16::try_from(s.len()).map_err(|_| "a name too long".to_string())?);
            self.put(at + 2, s.as_bytes());
            strings.insert(s, at);
        }
        let pool_end = (self.b.len() + 1) & !1;
        self.alloc(0, 2);
        self.u32(pool + 0x10, u32_of(strings.len() - 1)?);
        for (at, s) in &refs {
            let v = strings[s.as_str()];
            self.put(*at, &(v as u64).to_le_bytes());
        }
        self.u32(0x10, u32_of(strings[name] + 2)?);
        // (the pool's offset in 16 bits: past 64 KiB only its low bits, as the game's own large animation files have)
        self.u16(0x16, (pool & 0xffff) as u16);
        self.ptr(0xd0, pool + 0x14);
        self.u32(0xd8, u32_of(pool_end - pool)?);
        // the relocation table: one section of every pointer (and the game's five empty ones after it), a pointer an
        // entry
        let count = self.ptrs.len();
        let rlt = self.alloc(0x10 + 6 * 0x18 + 8 * count, 8);
        self.put(pool + 8, &((rlt - pool) as u64).to_le_bytes());
        self.put(rlt, b"_RLT");
        let rlt32 = u32_of(rlt)?;
        self.u32(rlt + 4, rlt32);
        self.u32(rlt + 8, 6);
        let mut ptrs = std::mem::take(&mut self.ptrs);
        ptrs.sort_unstable();
        self.u32(rlt + 0x18, 0); // (section 0: from the start to the table, every entry)
        self.u32(rlt + 0x1c, rlt32);
        self.u32(rlt + 0x20, 0);
        self.u32(rlt + 0x24, u32_of(count)?);
        for k in 1..6 {
            let s = rlt + 0x10 + 0x18 * k;
            self.u32(s + 8, rlt32);
            self.u32(s + 0x10, u32_of(count)?);
        }
        for (i, at) in ptrs.iter().enumerate() {
            let e = rlt + 0x10 + 6 * 0x18 + 8 * i;
            self.u32(e, u32_of(*at)?);
            self.u16(e + 4, 1);
            self.b[e + 6] = 1;
        }
        self.u32(0x18, rlt32);
        let len = u32_of(self.b.len())?;
        self.u32(0x1c, len);
        Ok(self.b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dictionary_of_one_and_of_several() {
        let one = res_dic(&["Wait"]).expect("one");
        assert_eq!(one.len(), 2);
        assert_eq!(one[0].left, 1);
        let many = res_dic(&["Wait", "Walk", "Run", "Jump"]).expect("several");
        assert_eq!(many.len(), 5);
        assert!(many[1..].iter().all(|n| n.bit >= 0));
        assert!(res_dic(&["A", "A"]).is_err());
    }
}
