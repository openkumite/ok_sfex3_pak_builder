//! A memory card in the first slot: the program's files on it, as its library's functions give them.
use crate::ee::Ee;
use std::collections::BTreeMap;

const NONE: i32 = -4;

#[derive(Default)]
pub struct Card {
    /// By path; a folder's ends with a slash.
    files: BTreeMap<String, Vec<u8>>,
    folder: String,
    open: Vec<Option<(String, usize)>>,
    /// The last function's number and result, until the program asks.
    done: Option<(u32, i32)>,
    known: bool,
    /// Something was written: to be saved.
    pub changed: bool,
}

impl Card {
    pub fn load(data: &[u8]) -> Self {
        let mut files = BTreeMap::new();
        let mut rest = data;
        while let Some((size, r)) = rest.split_first_chunk::<8>() {
            let size = u64::from_le_bytes(*size);
            let (name, len) = ((size & 0xffff) as usize, (size >> 16) as usize);
            let Some((name, r)) = r.split_at_checked(name) else { break };
            let Some((file, r)) = r.split_at_checked(len) else { break };
            files.insert(String::from_utf8_lossy(name).into_owned(), file.to_vec());
            rest = r;
        }
        Self { files, ..Default::default() }
    }
    pub fn save(&self) -> Vec<u8> {
        let one = |(name, file): (&String, &Vec<u8>)| {
            let size = name.len() as u64 | (file.len() as u64) << 16;
            [&size.to_le_bytes(), name.as_bytes(), file].concat()
        };
        self.files.iter().flat_map(one).collect()
    }
    fn path(&self, name: &str) -> String {
        let name = if name.starts_with('/') { name.into() } else { format!("{}/{name}", self.folder) };
        let parts: Vec<&str> = name.split('/').filter(|p| !matches!(*p, "" | ".")).collect();
        parts.iter().map(|p| format!("/{p}")).collect()
    }
    fn is_folder(&self, path: &str) -> bool {
        path.is_empty() || self.files.contains_key(&format!("{path}/"))
    }

    /// The program calls this function of the library.
    pub fn ask(&mut self, ee: &mut Ee, function: &str) {
        let (a, b, c, d) = (ee.arg(0), ee.arg(1), ee.arg(2), ee.arg(3));
        if function == "sceMcSync" {
            let Some((number, result)) = self.done.take() else { return ee.answer(u32::MAX) };
            for (to, v) in [(b, number), (c, result as u32)] {
                if to != 0 {
                    ee.set_u32(to, v);
                }
            }
            return ee.answer(1);
        }
        let card = a == 0 && b == 0;
        let fd = a as usize;
        let (number, result) = match function {
            "sceMcGetInfo" => {
                for (to, v) in [(c, 2), (d, 7000), (ee.arg(4), 1)] {
                    if to != 0 {
                        ee.set_u32(to, if card { v } else { 0 });
                    }
                }
                // a card nobody has asked about yet is a new one
                let new = card && !std::mem::replace(&mut self.known, true);
                (1, if !card { -10 } else { -i32::from(new) })
            }
            "sceMcClose" => (3, self.open.get_mut(fd).and_then(Option::take).map_or(NONE, |_| 0)),
            "sceMcSeek" => (4, self.seek(fd, b as i32, c)),
            "sceMcRead" => (5, self.read(ee, fd, b, c as usize)),
            "sceMcWrite" => (6, self.write(fd, ee.bytes(b, c as usize))),
            _ if !card => (2, -10),
            "sceMcOpen" => (2, self.open(&ee.text(c), d)),
            "sceMcMkdir" => {
                let path = self.path(&ee.text(c));
                let new = !self.is_folder(&path);
                if new {
                    self.files.insert(path + "/", vec![]);
                    self.changed = true;
                }
                (11, if new { 0 } else { NONE })
            }
            "sceMcChdir" => {
                let path = self.path(&ee.text(c));
                let there = self.is_folder(&path);
                if there {
                    self.folder = path;
                }
                if d != 0 {
                    ee.write(d, format!("{}/\0", self.folder).as_bytes());
                }
                (12, if there { 0 } else { NONE })
            }
            "sceMcGetDir" => {
                let (most, to) = (ee.arg(4) as usize, ee.arg(5));
                let list = if d == 0 { self.list(&ee.text(c)) } else { Some(vec![]) };
                let found = list.map(|l| l.into_iter().take(most).collect::<Vec<_>>());
                for (i, (name, size)) in found.iter().flatten().enumerate() {
                    let mut entry = [0; 64];
                    // the times: any
                    entry[..16].copy_from_slice(&[0, 0, 0, 12, 1, 1, 0xd0, 7].repeat(2));
                    entry[16..20].copy_from_slice(&size.unwrap_or(0).to_le_bytes());
                    entry[20..22].copy_from_slice(&(if size.is_some() { 0x8497_u16 } else { 0x8427 }).to_le_bytes());
                    let name = name.as_bytes();
                    let len = name.len().min(31);
                    entry[32..32 + len].copy_from_slice(&name[..len]);
                    ee.write(to + i as u32 * 64, &entry);
                }
                (13, found.map_or(NONE, |f| f.len() as i32))
            }
            "sceMcDelete" => {
                let path = self.path(&ee.text(c));
                let gone = self.files.remove(&path).or_else(|| self.files.remove(&format!("{path}/")));
                self.changed |= gone.is_some();
                (15, gone.map_or(NONE, |_| 0))
            }
            "sceMcFormat" => {
                self.files.clear();
                self.changed = true;
                (16, 0)
            }
            _ => (17, 0),
        };
        self.done = Some((number, result));
        ee.answer(0);
    }

    fn open(&mut self, name: &str, how: u32) -> i32 {
        let path = self.path(name);
        let folder = path.rsplit_once('/').is_none_or(|p| self.is_folder(p.0));
        if how & 0x200 != 0 && folder && !self.is_folder(&path) {
            self.files.entry(path.clone()).or_default();
            self.changed = true;
        }
        if !self.files.contains_key(&path) {
            return NONE;
        }
        let free = self.open.iter().position(Option::is_none).unwrap_or(self.open.len());
        self.open.resize(self.open.len().max(free + 1), None);
        self.open[free] = Some((path, 0));
        free as i32
    }
    /// An open file, and where in it.
    fn at(&mut self, fd: usize) -> Option<(&mut Vec<u8>, &mut usize)> {
        let (path, at) = self.open.get_mut(fd)?.as_mut()?;
        Some((self.files.get_mut(path)?, at))
    }
    fn seek(&mut self, fd: usize, by: i32, from: u32) -> i32 {
        let Some((file, at)) = self.at(fd) else { return NONE };
        let from = [0, *at, file.len()].get(from as usize).copied().unwrap_or(0);
        *at = (from as i64 + i64::from(by)).clamp(0, file.len() as i64) as usize;
        *at as i32
    }
    fn read(&mut self, ee: &mut Ee, fd: usize, to: u32, len: usize) -> i32 {
        let Some((file, at)) = self.at(fd) else { return NONE };
        // (it may be a shorter one by now: deleted and made anew)
        let data = file.get(*at..at.saturating_add(len).min(file.len())).unwrap_or_default();
        ee.write(to, data);
        *at += data.len();
        data.len() as i32
    }
    fn write(&mut self, fd: usize, data: &[u8]) -> i32 {
        let Some((file, at)) = self.at(fd) else { return NONE };
        let end = *at + data.len();
        file.resize(file.len().max(end), 0);
        file[*at..end].copy_from_slice(data);
        *at = end;
        self.changed = true;
        data.len() as i32
    }
    /// What fits a name with * and ? in it, folders without a size. None: there is no such folder.
    fn list(&self, name: &str) -> Option<Vec<(String, Option<u32>)>> {
        let path = self.path(name);
        let (folder, like) = path.rsplit_once('/').unwrap_or(("", "*"));
        if !self.is_folder(folder) {
            return None;
        }
        let dots = [".", ".."].into_iter().filter(|_| !folder.is_empty()).map(|d| (d.to_string(), None));
        let files = self.files.iter().filter_map(|(path, file)| {
            let name = path.strip_prefix(folder)?.strip_prefix('/')?;
            match name.strip_suffix('/') {
                Some(folder) => (!folder.contains('/')).then(|| (folder.to_string(), None)),
                None => (!name.is_empty() && !name.contains('/')).then(|| (name.to_string(), Some(file.len() as u32))),
            }
        });
        Some(dots.chain(files).filter(|(name, _)| fits(name.as_bytes(), like.as_bytes())).collect())
    }
}

fn fits(name: &[u8], like: &[u8]) -> bool {
    match (name, like) {
        (_, [b'*', rest @ ..]) => (0..=name.len()).any(|n| fits(&name[n..], rest)),
        ([_, name @ ..], [b'?', like @ ..]) => fits(name, like),
        ([a, name @ ..], [b, like @ ..]) => a == b && fits(name, like),
        ([], []) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_stay_on_the_card() {
        let mut c = Card::default();
        c.files.insert("/GAME/".into(), vec![]);
        assert_eq!(c.open("/OTHER/a", 0x203), NONE);
        assert_eq!(c.open("/GAME/a", 0x203), 0);
        assert_eq!(c.write(0, &[1, 2, 3]), 3);
        assert_eq!((c.seek(0, -1, 2), c.write(0, &[9, 9])), (2, 2));
        let c = Card::load(&c.save());
        assert_eq!(c.files["/GAME/a"], [1, 2, 9, 9]);
        assert_eq!(c.list("/GAME/?*").unwrap().len(), 3);
        assert_eq!(c.list("/G*").unwrap(), [("GAME".to_string(), None)]);
        assert!(c.list("/NO/*").is_none());
    }

    #[test]
    fn an_open_file_may_be_made_anew() {
        let mut ee = Ee::new(&crate::ee::tests::program()).unwrap();
        let mut c = Card::default();
        assert_eq!((c.open("/a", 0x203), c.write(0, &[1; 9])), (0, 9));
        c.files.clear();
        assert_eq!(c.open("/a", 0x203), 1);
        assert_eq!(c.read(&mut ee, 0, 0x10_0000, 4), 0);
    }
}
