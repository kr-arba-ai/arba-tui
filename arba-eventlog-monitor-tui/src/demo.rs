//! `--demo`에서 쓰는 가짜 이벤트. 로그에 아무것도 쓰지 않고 실시간 화면을 볼 때 쓴다.

use std::{
    sync::mpsc::{Receiver, channel},
    thread,
    time::Duration,
};

use crate::{
    event::Event,
    log::{DAYS, Msg, now},
    rain::hash,
};

/// (원본, 번호, 수준, 딸린 값, 설명)
type Sample = (&'static str, u32, u8, &'static [&'static str], &'static str);

const SAMPLES: [Sample; 8] = [
    (
        "Application Error",
        1000,
        2,
        &["demo-editor.exe", "1.2.0.0", "0", "ntdll.dll", "10.0", "0", "c0000005", "1a2b3c"],
        "오류 있는 응용 프로그램 이름: demo-editor.exe\n오류 있는 모듈 이름: ntdll.dll\n예외 코드: 0xc0000005",
    ),
    ("Application Hang", 1002, 2, &["demo-player.exe"], "demo-player.exe 프로그램이 응답하지 않아 닫혔습니다."),
    ("Service Control Manager", 7034, 2, &["데모 동기화 서비스", "1"], "데모 동기화 서비스가 예기치 않게 종료되었습니다."),
    ("Microsoft-Windows-DNS-Client", 1014, 3, &[], "example.com 이름을 확인하는 동안 시간이 초과되었습니다."),
    ("Microsoft-Windows-WindowsUpdateClient", 20, 2, &[], "설치 실패: 데모 업데이트를 설치하지 못했습니다."),
    ("disk", 153, 3, &[], "디스크 9의 IO 작업이 다시 시도되었습니다."),
    ("Microsoft-Windows-Kernel-PnP", 225, 3, &[], "데모 장치를 제거하지 못했습니다."),
    ("Microsoft-Windows-Kernel-Power", 41, 1, &[], "시스템이 정상적으로 종료되지 않고 다시 부팅되었습니다."),
];

pub fn event(sample: usize, record: u64, time: i64) -> Event {
    let (provider, id, level, data, message) = SAMPLES[sample % SAMPLES.len()];
    let data: Vec<String> = data.iter().map(|s| s.to_string()).collect();
    Event::new(time, "데모".into(), record, provider, id, level, &data, message)
}

pub fn spawn() -> Receiver<Msg> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        let past = (0..160)
            .map(|i| {
                let sample = [3, 5, 6, 6, 0, 1, 2, 4][(hash(i, 1) % 8) as usize];
                event(sample, i, now() - (hash(i, 2) % (DAYS as u64 * 86_400)) as i64)
            })
            .collect();
        let mut open = tx.send(Msg::Past(past)).is_ok() && tx.send(Msg::PastDone).is_ok();
        let mut i = 0;
        while open {
            thread::sleep(Duration::from_secs(6));
            open = tx.send(Msg::Live(event(i, 1000 + i as u64, now()))).is_ok();
            i += 1;
        }
    });
    rx
}
