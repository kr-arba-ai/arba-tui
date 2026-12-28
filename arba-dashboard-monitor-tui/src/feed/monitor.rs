//! 서버마다 스레드 하나로 확인하고, 결과를 모아 상태와 장애 기록을 만든다.

use std::{
    collections::VecDeque,
    io,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

use chrono::{DateTime, Local};

use super::{
    config::Target,
    probe::{Outcome, Prober},
};

const HISTORY: usize = 1000;
const EVENTS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// 아직 확인 전
    Waiting,
    Ok,
    Slow,
    /// 실패했지만 장애로 볼 만큼 이어지지 않음
    Unstable,
    Down,
}

pub struct Check {
    /// 결과가 나온 시각(모니터를 켠 뒤 지난 초)
    pub at: f64,
    pub state: State,
    pub outcome: Outcome,
}

impl Check {
    pub fn alive(&self) -> bool {
        self.outcome.error.is_none()
    }
}

pub struct Outage {
    lane: u64,
    pub name: String,
    pub reason: String,
    pub start: DateTime<Local>,
    pub end: Option<DateTime<Local>>,
}

pub struct Lane {
    id: u64,
    pub target: Target,
    pub history: VecDeque<Check>,
    pub total: u64,
    pub good: u64,
    fails: u32,
    first_fail: Option<DateTime<Local>>,
    /// 보내면 바로 확인하고, 버리면 스레드가 끝난다.
    trigger: Sender<()>,
}

pub struct Summary {
    pub average: f64,
    pub p95: f64,
    pub max: f64,
}

impl Lane {
    pub fn state(&self) -> State {
        self.history.back().map_or(State::Waiting, |c| c.state)
    }

    pub fn uptime(&self) -> Option<f64> {
        (self.total > 0).then(|| self.good as f64 / self.total as f64 * 100.0)
    }

    /// 성공한 응답만 계산한다.
    pub fn summary(&self) -> Option<Summary> {
        let mut ms: Vec<f64> =
            self.history.iter().filter(|c| c.alive()).map(|c| c.outcome.ms).collect();
        ms.sort_by(f64::total_cmp);
        let max = *ms.last()?;
        let p95 = ms[(ms.len() * 95).div_ceil(100) - 1];
        Some(Summary { average: ms.iter().sum::<f64>() / ms.len() as f64, p95, max })
    }
}

pub struct Monitor {
    pub lanes: Vec<Lane>,
    pub outages: VecDeque<Outage>,
    pub epoch: Instant,
    next_id: u64,
    tx: Sender<(u64, Instant, Outcome)>,
    rx: Receiver<(u64, Instant, Outcome)>,
}

impl Monitor {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { lanes: Vec::new(), outages: VecDeque::new(), epoch: Instant::now(), next_id: 0, tx, rx }
    }

    /// 바뀌지 않은 서버는 기록을 그대로 이어 간다.
    pub fn set_targets(&mut self, targets: Vec<Target>) -> io::Result<()> {
        let mut old = std::mem::take(&mut self.lanes);
        for target in targets {
            let lane = match old.iter().position(|l| l.target == target) {
                Some(i) => old.remove(i),
                None => self.start(target)?,
            };
            self.lanes.push(lane);
        }
        // 목록에서 빠진 서버의 장애는 더 지켜볼 수 없으므로 여기서 닫는다.
        for lane in old {
            self.close_outage(lane.id, Local::now());
        }
        Ok(())
    }

    fn start(&mut self, target: Target) -> io::Result<Lane> {
        let id = self.next_id;
        self.next_id += 1;
        let (trigger, wake) = mpsc::channel();
        let (tx, job) = (self.tx.clone(), target.clone());
        thread::Builder::new().name(format!("probe-{id}")).spawn(move || {
            let interval = job.interval;
            let prober = Prober::new(job);
            loop {
                let started = Instant::now();
                let outcome = prober.check();
                if tx.send((id, Instant::now(), outcome)).is_err() {
                    return;
                }
                // 확인하는 동안 쌓인 재촉은 방금 결과로 갈음한다.
                while wake.try_recv().is_ok() {}
                let left = interval.saturating_sub(started.elapsed()).max(Duration::from_millis(200));
                if let Err(RecvTimeoutError::Disconnected) = wake.recv_timeout(left) {
                    return;
                }
            }
        })?;
        Ok(Lane {
            id,
            target,
            history: VecDeque::new(),
            total: 0,
            good: 0,
            fails: 0,
            first_fail: None,
            trigger,
        })
    }

    pub fn check_now(&self) {
        for lane in &self.lanes {
            let _ = lane.trigger.send(());
        }
    }

    /// 새 결과를 반영하고, 이번에 새로 장애가 난 서버가 있으면 true.
    pub fn poll(&mut self) -> bool {
        let mut alarm = false;
        while let Ok((id, at, outcome)) = self.rx.try_recv() {
            let at = at.saturating_duration_since(self.epoch).as_secs_f64();
            alarm |= self.record(id, at, outcome, Local::now());
        }
        alarm
    }

    pub fn now(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64()
    }

    fn record(&mut self, id: u64, at: f64, outcome: Outcome, clock: DateTime<Local>) -> bool {
        let Some(lane) = self.lanes.iter_mut().find(|l| l.id == id) else { return false };
        lane.total += 1;
        let mut opened = None;
        let mut recovered = false;
        let state = if let Some(reason) = &outcome.error {
            lane.fails += 1;
            let start = *lane.first_fail.get_or_insert(clock);
            if lane.fails == lane.target.fail_after {
                opened = Some(Outage {
                    lane: id,
                    name: lane.target.name.clone(),
                    reason: reason.clone(),
                    start,
                    end: None,
                });
            }
            if lane.fails >= lane.target.fail_after { State::Down } else { State::Unstable }
        } else {
            lane.good += 1;
            recovered = lane.fails >= lane.target.fail_after;
            lane.fails = 0;
            lane.first_fail = None;
            if outcome.ms >= lane.target.slow_ms { State::Slow } else { State::Ok }
        };
        if lane.history.len() == HISTORY {
            lane.history.pop_front();
        }
        lane.history.push_back(Check { at, state, outcome });
        if recovered {
            self.close_outage(id, clock);
        }
        let alarm = opened.is_some();
        if let Some(o) = opened {
            if self.outages.len() == EVENTS {
                self.outages.pop_front();
            }
            self.outages.push_back(o);
        }
        alarm
    }

    fn close_outage(&mut self, id: u64, clock: DateTime<Local>) {
        if let Some(o) = self.outages.iter_mut().rev().find(|o| o.lane == id && o.end.is_none()) {
            o.end = Some(clock);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::feed::{config, demo};

    /// 스레드 없이 결과를 직접 넣어 볼 수 있는 모니터.
    pub fn offline(names: &[&str]) -> Monitor {
        let mut m = Monitor::new();
        for (id, name) in names.iter().enumerate() {
            let text = format!("[[server]]\nname = \"{name}\"\nurl = \"http://localhost\"");
            m.lanes.push(Lane {
                id: id as u64,
                target: config::parse(&text).unwrap().remove(0),
                history: VecDeque::new(),
                total: 0,
                good: 0,
                fails: 0,
                first_fail: None,
                trigger: mpsc::channel().0,
            });
        }
        m
    }

    pub fn feed(m: &mut Monitor, id: u64, at: f64, ms: f64, error: Option<&str>) -> bool {
        let clock = Local::now() - Duration::from_secs(3600) + Duration::from_secs_f64(at);
        m.record(id, at, Outcome { ms, code: None, error: error.map(str::to_owned) }, clock)
    }

    #[test]
    fn outage_starts_after_repeated_failures_and_ends_on_recovery() {
        let mut m = offline(&["a", "b"]);
        assert_eq!(m.lanes[0].state(), State::Waiting);
        feed(&mut m, 0, 1.0, 20.0, None);
        assert_eq!(m.lanes[0].state(), State::Ok);
        assert!(!feed(&mut m, 0, 2.0, 20.0, Some("x")));
        assert_eq!(m.lanes[0].state(), State::Unstable);
        assert!(m.outages.is_empty());
        assert!(feed(&mut m, 0, 7.0, 20.0, Some("y")));
        assert!(!feed(&mut m, 0, 12.0, 20.0, Some("y")));
        assert_eq!(m.lanes[0].state(), State::Down);
        feed(&mut m, 1, 13.0, 20.0, None);
        assert!(m.outages[0].end.is_none());
        feed(&mut m, 0, 62.0, 1500.0, None);
        assert_eq!(m.lanes[0].state(), State::Slow);
        assert_eq!(m.outages.len(), 1);
        // 장애 시간은 첫 실패부터 센다.
        let o = &m.outages[0];
        assert!(((o.end.unwrap() - o.start).num_seconds() - 60).abs() <= 1);
        assert_eq!(m.lanes[0].uptime(), Some(40.0));
    }

    #[test]
    fn summary_uses_successful_checks() {
        let mut m = offline(&["a"]);
        assert!(m.lanes[0].summary().is_none());
        for i in 1..=100 {
            feed(&mut m, 0, i as f64, i as f64, None);
        }
        feed(&mut m, 0, 101.0, 9999.0, Some("x"));
        let s = m.lanes[0].summary().unwrap();
        assert_eq!((s.average, s.p95, s.max), (50.5, 95.0, 100.0));
    }

    #[test]
    fn reload_keeps_unchanged_servers() {
        let addr = demo::serve(|_| (Duration::ZERO, 200)).unwrap();
        let conf = |names: &[&str]| {
            let list: String = names
                .iter()
                .map(|n| format!("[[server]]\nname = \"{n}\"\nurl = \"http://{addr}\"\n"))
                .collect();
            config::parse(&list).unwrap()
        };
        let mut m = Monitor::new();
        m.set_targets(conf(&["a", "b"])).unwrap();
        let limit = Instant::now() + Duration::from_secs(5);
        while m.lanes.iter().any(|l| l.total == 0) && Instant::now() < limit {
            m.poll();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(m.lanes.iter().all(|l| l.state() == State::Ok));
        m.set_targets(conf(&["c", "b"])).unwrap();
        assert_eq!((m.lanes[0].total, m.lanes[1].total), (0, 1));
        // 간격(5초)을 기다리지 않고 바로 확인한다.
        m.check_now();
        let limit = Instant::now() + Duration::from_secs(3);
        while m.lanes[1].total < 2 && Instant::now() < limit {
            m.poll();
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(m.lanes[1].total, 2);
    }
}
