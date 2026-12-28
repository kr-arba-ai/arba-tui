//! 수집한 프로세스를 화면에 보일 줄로 바꾼다(묶기, 거르기, 정렬).

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};

use crate::collect::Process;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Cpu,
    Memory,
    Io,
    Name,
}

impl Sort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU순",
            Self::Memory => "메모리순",
            Self::Io => "I/O순",
            Self::Name => "이름순",
        }
    }
}

/// 목록의 한 줄이자 물고기 한 마리. 묶어 보기에서는 이름이 같은 프로세스 여럿이다.
#[derive(Clone, Debug)]
pub struct Row {
    pub key: u64,
    pub name: String,
    pub count: usize,
    /// 묶음에서 메모리를 가장 많이 쓰는 프로세스
    pub main: Process,
    pub cpu: f32,
    pub mem: u64,
    pub working_set: u64,
    pub threads: u32,
    pub handles: u32,
    pub read_ps: u64,
    pub write_ps: u64,
    /// 가장 먼저 켜진 프로세스 기준(초)
    pub age: u64,
}

impl Row {
    pub fn io(&self) -> u64 {
        self.read_ps + self.write_ps
    }
}

pub fn hash(value: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

/// 이 프로세스가 들어가는 줄의 열쇠
pub fn key(p: &Process, grouped: bool) -> u64 {
    if grouped { hash(p.name.to_lowercase()) } else { hash((p.pid, p.created)) }
}

pub fn rows(processes: &[Process], grouped: bool) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    let mut index: HashMap<u64, usize> = HashMap::new();
    for p in processes {
        let key = key(p, grouped);
        let Some(&i) = index.get(&key) else {
            index.insert(key, out.len());
            out.push(Row {
                key,
                name: p.name.clone(),
                count: 1,
                main: p.clone(),
                cpu: p.cpu,
                mem: p.mem,
                working_set: p.working_set,
                threads: p.threads,
                handles: p.handles,
                read_ps: p.read_ps,
                write_ps: p.write_ps,
                age: p.age,
            });
            continue;
        };
        let row = &mut out[i];
        row.count += 1;
        row.cpu += p.cpu;
        row.mem += p.mem;
        row.working_set += p.working_set;
        row.threads += p.threads;
        row.handles += p.handles;
        row.read_ps += p.read_ps;
        row.write_ps += p.write_ps;
        row.age = row.age.max(p.age);
        if p.mem > row.main.mem {
            row.main = p.clone();
        }
    }
    out
}

/// 이름 일부 또는 PID로 거른다.
pub fn matches(row: &Row, filter: &str) -> bool {
    filter.is_empty()
        || row.name.to_lowercase().contains(&filter.to_lowercase())
        || (row.count == 1 && row.main.pid.to_string() == filter)
}

pub fn sort(rows: &mut [Row], by: Sort) {
    rows.sort_by(|a, b| {
        let cpu = b.cpu.total_cmp(&a.cpu);
        let mem = b.mem.cmp(&a.mem);
        match by {
            Sort::Cpu => cpu.then(mem),
            Sort::Memory => mem.then(cpu),
            Sort::Io => b.io().cmp(&a.io()).then(cpu).then(mem),
            Sort::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        }
        .then(a.main.pid.cmp(&b.main.pid))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, name: &str, cpu: f32, mem: u64) -> Process {
        Process { pid, name: name.into(), cpu, mem, threads: 2, ..Default::default() }
    }

    #[test]
    fn grouping_filtering_sorting() {
        let all = [
            process(1, "chrome", 1.0, 10),
            process(2, "Code", 5.0, 15),
            process(3, "Chrome", 2.0, 20),
        ];
        let mut grouped = rows(&all, true);
        sort(&mut grouped, Sort::Memory);
        assert_eq!(grouped.len(), 2);
        assert_eq!((grouped[0].count, grouped[0].cpu, grouped[0].mem), (2, 3.0, 30));
        assert_eq!((grouped[0].main.pid, grouped[0].threads), (3, 4));
        sort(&mut grouped, Sort::Cpu);
        assert_eq!(grouped[0].name, "Code");

        let single = rows(&all, false);
        assert_eq!(single.len(), 3);
        assert_eq!(single.iter().filter(|r| matches(r, "CHR")).count(), 2);
        assert_eq!(single.iter().filter(|r| matches(r, "2")).count(), 1);
    }
}
