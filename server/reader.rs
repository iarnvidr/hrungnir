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
    static DIRECTORY: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static MATCHES: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

// Keep names in popularity order. The browser owns their display spelling.
#[no_mangle]
pub extern "C" fn set_directory() {
    INPUT.with_borrow(|buf| {
        let names = std::str::from_utf8(buf).unwrap_or_default().lines()
            .map(|s| s.to_ascii_lowercase().replace('_', "")).collect();
        DIRECTORY.with_borrow_mut(|list| *list = names);
    });
}

// One substitution, omission, insertion or transposition. Only compare full
// names, so a short typo cannot displace useful prefix matches.
fn nearby(a: &[u8], b: &[u8]) -> bool {
    if a.len().abs_diff(b.len()) > 1 { return false; }
    let i = a.iter().zip(b).take_while(|(x,y)| x == y).count();
    let (a,b) = (&a[i..],&b[i..]);
    match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Less => a == &b[1..],
        std::cmp::Ordering::Greater => &a[1..] == b,
        std::cmp::Ordering::Equal => a.is_empty() || a[1..] == b[1..] ||
            (a.len()>=2 && a[0]==b[1] && a[1]==b[0] && a[2..]==b[2..]),
    }
}

fn suggestions(names: &[String], query: &str) -> Vec<u32> {
    let mut groups: [Vec<u32>; 4] = Default::default();
    for (i,name) in names.iter().enumerate() {
        let group = if name == query { 0 }
            else if name.starts_with(query) { 1 }
            else if query.len() >= 3 && name.contains(query) { 2 }
            else if query.len() >= 4 && nearby(name.as_bytes(),query.as_bytes()) { 3 }
            else { continue };
        if groups[group].len() < 12 { groups[group].push(i as u32); }
    }
    groups.into_iter().enumerate().flat_map(|(rank,ids)|
        ids.into_iter().flat_map(move |id| [id,rank as u32])
    ).take(24).collect()
}

#[no_mangle]
pub extern "C" fn suggest() -> usize {
    INPUT.with_borrow(|buf| DIRECTORY.with_borrow(|names| MATCHES.with_borrow_mut(|result| {
        *result = suggestions(names, std::str::from_utf8(buf).unwrap_or_default());
        result.len()
    })))
}

#[no_mangle]
pub extern "C" fn matches_ptr() -> *const u32 {
    MATCHES.with_borrow(|v| v.as_ptr())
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
    fn directory_matches_are_ranked_and_bounded() {
        let names = ["esoccer","soccernews","soccer","soccers"].map(String::from);
        assert_eq!(suggestions(&names,"soccer"), [2,0,1,1,3,1,0,2]);
        assert_eq!(suggestions(&names,"soccre"), [2,3]);
        assert!(nearby(b"soer", b"socer") && nearby(b"soccer", b"socer"));
        assert!(!nearby(b"soccer", b"score"));
        assert_eq!(suggestions(&vec!["games".into();100],"ga").len(),24);
    }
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
