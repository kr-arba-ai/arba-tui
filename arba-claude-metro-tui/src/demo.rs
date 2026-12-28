//! `--demo`: 실제 기록 없이 화면을 시험하는 가짜 열차.

use std::{
    sync::mpsc::{Receiver, sync_channel},
    thread,
    time::{Duration, SystemTime},
};

use crate::{
    brief::Mark,
    map::Hub,
    sessions::{Session, Status, Stop},
};

const WORK: [(Hub, &str); 9] = [
    (Hub::Read, "README.md 읽기"),
    (Hub::Search, "코드 검색"),
    (Hub::Edit, "main.rs 수정"),
    (Hub::Test, "테스트"),
    (Hub::Web, "웹 검색: 터미널 색"),
    (Hub::Edit, "ui.rs 수정"),
    (Hub::Run, "스크립트 실행"),
    (Hub::Git, "Git 작업"),
    (Hub::Helper, "보조에게 맡김: 문서 확인"),
];
const STEPS: [&str; 5] = ["구조 파악", "기록 읽기", "화면 만들기", "시험", "빌드"];

pub fn spawn() -> Receiver<Vec<Session>> {
    let (tx, rx) = sync_channel(2);
    thread::spawn(move || {
        let start = SystemTime::now();
        let mut tick = 0usize;
        loop {
            if tx.send((0..7).map(|i| session(i, tick, start)).collect()).is_err() {
                return;
            }
            tick += 1;
            thread::sleep(Duration::from_secs(1));
        }
    });
    rx
}

fn session(i: usize, tick: usize, start: SystemTime) -> Session {
    let pace = 3 + i % 3;
    let status = match i {
        5 => Status::Waiting,
        6 => Status::Idle,
        _ => Status::Busy,
    };
    let tick = if status == Status::Busy { tick + i } else { 12 };
    let at = |t: usize| {
        start + Duration::from_secs(t as u64) - Duration::from_secs(60 + i as u64 * 40)
    };
    let mut stops: Vec<Stop> = (0..=tick / pace)
        .map(|n| {
            let (hub, text) = WORK[(n + i * 2) % WORK.len()];
            let left = (tick >= n * pace + pace - 1).then(|| at(n * pace + pace - 1));
            Stop { seq: n as u64 + 1, hub, text: text.into(), at: at(n * pace), left }
        })
        .collect();
    if status == Status::Waiting {
        let seq = stops.len() as u64 + 1;
        let text = "질문하고 답을 기다림".into();
        stops.push(Stop { seq, hub: Hub::Talk, text, at: at(12), left: None });
    }
    let done = if status == Status::Idle { STEPS.len() } else { i % 4 };
    let steps = STEPS.iter().enumerate().map(|(n, s)| {
        let mark = match n.cmp(&done) {
            std::cmp::Ordering::Less => Mark::Done,
            std::cmp::Ordering::Equal => Mark::Now,
            std::cmp::Ordering::Greater => Mark::Todo,
        };
        (mark, (*s).to_owned())
    });
    Session {
        pid: i as u32 + 1,
        status,
        since: at(0),
        started: at(0),
        project: format!("demo-project-{}", i + 1),
        stops: stops.split_off(stops.len().saturating_sub(40)),
        steps: steps.collect(),
        subagents: usize::from(i == 2) * 2,
    }
}
