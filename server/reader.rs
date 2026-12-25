//! Browser-side indexes. JS copies UTF-8 once per dataset, then reads ordered
//! (source index, nesting depth, direct reply count) triples from Wasm memory.
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BTreeMap;

#[derive(Default)]
struct Row {
    text: String,
    group: String,
    parent: String,
    score: Option<i32>,
    time: Option<i64>,
    children: Vec<usize>,
}

#[derive(Default)]
struct Index {
    rows: Vec<Row>,
    ids: BTreeMap<String, usize>,
    roots: Vec<usize>,
    output: Vec<u32>,
    order: Option<u32>,
}

impl Index {
    fn link(&mut self) {
        for i in 0..self.rows.len() {
            match self.ids.get(&self.rows[i].parent) {
                Some(&parent) if parent != i => self.rows[parent].children.push(i),
                _ => self.roots.push(i),
            }
        }
        // Keep orphaned and cyclic replies accessible. Break each cycle once.
        let mut seen = vec![false; self.rows.len()];
        let mut stack = self.roots.clone();
        for start in 0..=self.rows.len() {
            if start > 0 && !seen[start-1] {
                self.roots.push(start-1);
                stack.push(start-1);
            }
            while let Some(i) = stack.pop() {
                if !std::mem::replace(&mut seen[i],true) {
                    stack.extend(self.rows[i].children.iter().copied());
                }
            }
        }
    }

    fn sort(&mut self, order: u32) {
        if self.order == Some(order) { return; }
        let ranks: Vec<_> = self.rows.iter().enumerate().map(|(i,r)| {
            let rank = match order {
                1 => r.time.map(i128::from),
                2 => r.time.map(|v| -i128::from(v)),
                3 => Some(r.children.len() as i128),
                _ => r.score.map(i128::from),
            };
            (Reverse(rank),i)
        }).collect();
        self.roots.sort_unstable_by_key(|&i| ranks[i]);
        for row in &mut self.rows {
            row.children.sort_unstable_by_key(|&i| ranks[i]);
        }
        self.order = Some(order);
    }

    fn select(&mut self, discussion: bool, order: u32, query: &str, group: &str) {
        let q = query.trim().to_lowercase();
        let words: Vec<_> = q.split_whitespace().collect();
        self.output.clear();
        if !discussion {
            for (i,row) in self.rows.iter().enumerate() {
                if (group.is_empty() || group == row.group) && words.iter().all(|w| row.text.contains(w)) {
                    self.output.extend([i as u32,0,0]);
                }
            }
            return;
        }
        self.sort(order);
        let mut stack: Vec<_> = self.roots.iter().rev().map(|&i|(i,0)).collect();
        let mut seen = vec![false; self.rows.len()];
        while let Some((i,depth)) = stack.pop() {
            if std::mem::replace(&mut seen[i],true) { continue; }
            let row = &self.rows[i];
            if words.iter().all(|w| row.text.contains(w)) {
                self.output.extend([i as u32,if words.is_empty() {depth} else {0},row.children.len() as u32]);
            }
            stack.extend(row.children.iter().rev().map(|&child|(child,depth+1)));
        }
    }
}

thread_local! {
    static DATA: RefCell<[Index;2]> = RefCell::new(Default::default());
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

// The browser writes into a resized buffer owned by Rust. No raw pointer
// supplied by the caller is ever dereferenced by Rust.
#[no_mangle]
pub extern "C" fn reserve(len: usize) -> *mut u8 {
    INPUT.with_borrow_mut(|b| { b.resize(len,0); b.as_mut_ptr() })
}

#[no_mangle]
pub extern "C" fn index(slot: usize) {
    INPUT.with_borrow(|buf| {
        let mut data = Index::default();
        for line in std::str::from_utf8(buf).unwrap_or_default().lines() {
            let mut fields = line.split('\t');
            let id = fields.next().unwrap_or_default();
            if !id.is_empty() { data.ids.insert(id.into(),data.rows.len()); }
            data.rows.push(Row {
                parent: fields.next().unwrap_or_default().into(),
                score: fields.next().and_then(|v|v.parse().ok()),
                time: fields.next().and_then(|v|v.parse().ok()),
                group: fields.next().unwrap_or_default().into(),
                text: fields.next().unwrap_or_default().to_lowercase(),
                ..Row::default()
            });
        }
        if slot == 1 { data.link(); }
        DATA.with_borrow_mut(|all| all[slot] = data);
    })
}

#[no_mangle]
pub extern "C" fn select(slot: usize, order: u32) -> usize {
    INPUT.with_borrow(|buf| {
        let (q,group) = std::str::from_utf8(buf).unwrap_or_default().split_once('\t').unwrap_or_default();
        DATA.with_borrow_mut(|all| {
            let data = &mut all[slot];
            data.select(slot==1,order,q,group);
            data.output.len()
        })
    })
}

#[no_mangle]
pub extern "C" fn result(slot: usize) -> *const u32 {
    DATA.with_borrow(|all| all[slot].output.as_ptr())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn siblings_missing_scores_search_and_cycles() {
        INPUT.with_borrow_mut(|b| *b = b"a\tp\t\t1\t\tFirst\nb\tp\t-1\t2\t\tSecond\nc\ta\t8\t3\t\tChild\nd\te\t\t\t\tD\ne\td\t\t\t\tE".to_vec());
        index(1);
        DATA.with_borrow_mut(|all| {
            let d=&mut all[1];
            for (order,first) in [(0,1),(1,1),(2,0),(3,0)] {
                d.select(true,order,"","");
                assert_eq!(d.output.len(),15);
                assert_eq!(d.output[0],first);
            }
            d.select(true,0,"cHiLD","");
            assert_eq!(d.output,[2,0,0]);
        });
    }
    #[test]
    fn multiple_words_and_flair() {
        let mut d=Index::default();
        d.rows.push(Row{text:"abc xyz".into(),group:"Goal Clip".into(),..Row::default()});
        d.select(false,0,"XYZ ab","Goal Clip");
        assert_eq!(d.output,[0,0,0]);
        d.select(false,0,"abc","Other");
        assert!(d.output.is_empty());
    }
}
