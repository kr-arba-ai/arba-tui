//! 세션마다 열차 하나. 새 소식이 오면 지나갈 역을 줄 세우고 선로를 따라 움직인다.

use std::collections::VecDeque;

use crate::{
    map::{self, Hub, Point, Size},
    sessions::Session,
};

/// 초당 움직이는 점의 수(지도 너비 100칸 기준).
const SPEED: f32 = 34.0;
/// 밀린 역이 많으면 앞의 것은 건너뛴다.
const BACKLOG: usize = 3;

pub struct Train {
    /// 화면에 보이는 열차 번호. 빈 번호 중 가장 작은 것을 쓴다.
    pub number: usize,
    pub session: Session,
    pub at: Hub,
    next: VecDeque<Hub>,
    /// 지나갈 역들과 지금까지 간 비율
    trip: Option<(Vec<Hub>, f32)>,
    seen: u64,
}

impl Train {
    fn new(number: usize, session: Session) -> Self {
        let at = session.now().0;
        let seen = session.stops.last().map_or(0, |s| s.seq);
        Self { number, session, at, next: VecDeque::new(), trip: None, seen }
    }

    fn update(&mut self, session: Session) {
        for s in session.stops.iter().filter(|s| s.seq > self.seen) {
            push(&mut self.next, s.hub);
        }
        self.seen = session.stops.last().map_or(self.seen, |s| s.seq.max(self.seen));
        push(&mut self.next, session.now().0);
        while self.next.len() > BACKLOG {
            self.next.pop_front();
        }
        self.session = session;
    }

    pub fn moving(&self) -> bool {
        self.trip.is_some()
    }

    fn advance(&mut self, size: Size, secs: f32) {
        if self.trip.is_none() {
            let Some(to) = self.next.pop_front() else { return };
            if to == self.at {
                return;
            }
            self.trip = Some((map::route(self.at, to), 0.0));
        }
        let hurry = 1.0 + self.next.len() as f32 * 0.6;
        let scale = (f32::from(size.w) / 100.0).max(0.4);
        if let Some((hubs, t)) = &mut self.trip {
            let len = map::length(&track(size, hubs)).max(1.0);
            *t += SPEED * scale * hurry * secs / len;
            if *t >= 1.0 {
                self.at = hubs[hubs.len() - 1];
                self.trip = None;
            }
        }
    }

    /// 달리는 중이면 선로와 앞머리까지의 거리.
    pub fn on_track(&self, size: Size) -> Option<(Vec<Point>, f32)> {
        let (hubs, t) = self.trip.as_ref()?;
        let line = track(size, hubs);
        // 역에서 부드럽게 떠나고 멈춘다.
        let t = t.clamp(0.0, 1.0);
        let eased = t * t * (3.0 - 2.0 * t);
        let len = map::length(&line);
        Some((line, eased * len))
    }
}

fn push(next: &mut VecDeque<Hub>, hub: Hub) {
    if next.back() != Some(&hub) {
        next.push_back(hub);
    }
}

fn track(size: Size, hubs: &[Hub]) -> Vec<Point> {
    hubs.windows(2).flat_map(|h| size.track(h[0], h[1])).collect()
}

#[derive(Default)]
pub struct Yard {
    pub trains: Vec<Train>,
}

impl Yard {
    pub fn update(&mut self, sessions: Vec<Session>) {
        self.trains.retain(|t| sessions.iter().any(|s| s.pid == t.session.pid));
        for s in sessions {
            if let Some(t) = self.trains.iter_mut().find(|t| t.session.pid == s.pid) {
                t.update(s);
            } else {
                let free = (1..).find(|n| self.trains.iter().all(|t| t.number != *n));
                self.trains.push(Train::new(free.unwrap_or(1), s));
            }
        }
    }

    pub fn advance(&mut self, size: Size, secs: f32) {
        for t in &mut self.trains {
            t.advance(size, secs);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{Status, Stop};
    use std::time::SystemTime;

    fn session(pid: u32, hubs: &[Hub]) -> Session {
        let now = SystemTime::now();
        let stops = hubs.iter().enumerate().map(|(i, &hub)| Stop {
            seq: i as u64 + 1, hub, text: String::new(), at: now, left: Some(now),
        });
        Session {
            pid, status: Status::Busy, since: now, started: now, project: "p".into(),
            stops: stops.collect(), steps: vec![], subagents: 0,
        }
    }

    #[test]
    fn trains_visit_new_stops_then_wait_at_think() {
        let size = Size { w: 100, h: 30 };
        let mut yard = Yard::default();
        yard.update(vec![session(7, &[Hub::Read]), session(8, &[])]);
        assert_eq!(yard.trains[0].at, Hub::Think);
        yard.update(vec![session(7, &[Hub::Read, Hub::Edit]), session(8, &[])]);
        let mut visited = vec![];
        for _ in 0..200 {
            yard.advance(size, 0.05);
            if visited.last() != Some(&yard.trains[0].at) {
                visited.push(yard.trains[0].at);
            }
        }
        assert_eq!(visited, [Hub::Think, Hub::Edit, Hub::Think]);
        assert!(!yard.trains[1].moving());
        // 떠난 열차의 번호는 다시 쓴다.
        yard.update(vec![session(8, &[]), session(9, &[])]);
        let numbers: Vec<_> = yard.trains.iter().map(|t| (t.session.pid, t.number)).collect();
        assert_eq!(numbers, [(8, 2), (9, 1)]);
    }
}
