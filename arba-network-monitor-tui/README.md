# ARBA Network Monitor TUI

터미널 가운데에서 지구본이 돌고, 양옆에 이 PC의 네트워크 정보를 보여주는 프로그램입니다. 전부 Rust이고 Windows 전용입니다.

## 실행

`start.bat`을 두 번 누르면 새 Windows Terminal 창으로 열립니다. 실행 파일이 없으면 먼저 빌드합니다. 직접 빌드하려면:

```powershell
cargo build --release
.\target\release\arba-netmon.exe
```

화면은 최소 76x20, 권장 120x35 이상입니다.

| 키 | 하는 일 |
| --- | --- |
| `q`, `Esc` | 끝내기 |
| `space` | 회전 멈춤과 다시 시작 |
| 방향키 | 지구본 돌리기 |
| `h` | 내 위치로 돌아가기 |
| `a` | 연결선 켜고 끄기 |
| `PgUp`, `PgDn` | 연결 목록 넘기기 |
| `p` | 인터넷 응답 시간(1.1.1.1 핑) 켜고 끄기 |

## 보이는 것

- 지구본: 내 위치(◆)와 통신 중인 상대의 도시(●), 둘을 잇는 선. 내 위치는 시간대로 짐작합니다.
- 속도: 받기와 보내기, 켠 뒤로 주고받은 양
- 어댑터: 내 주소, 공유기, DNS, 응답 시간, 링크 속도
- 소켓: 연결됨, 대기 중, 닫는 중, UDP 개수
- 앱, 나라, 연결: 어떤 앱이 어디와 통신하는지

관리자 권한 터미널에서 실행하면 정밀 모드가 되어 앱별 속도와 UDP 상대도 나옵니다. 일반 모드에서는 Windows가 이 정보를 주지 않습니다.

밖으로 보내는 패킷은 공유기 핑과, `p`를 켰을 때의 1.1.1.1 핑뿐입니다.

## 위치 DB

상대의 도시와 나라는 [DB-IP Lite](https://db-ip.com)(CC BY 4.0) 파일에서 찾습니다. `data/geo/`에 `dbip-city-lite-*.mmdb`와 `dbip-asn-lite-*.mmdb`를 두면 그것을 쓰고, 없으면 옆 폴더 `arba-network-monitor/data/geo/`의 파일을 읽기만 합니다. 둘 다 없으면 위치 없이 돕니다.

## 구조

- `src/globe.rs`: 지구본, 연결선, 도시 표시
- `src/ui.rs`: 화면 배치와 패널
- `src/collect.rs`: 1초마다 상태 수집
- `src/geo.rs`, `src/names.rs`, `src/scope.rs`: 주소의 위치, 이름, 종류
- `src/win/`: Windows API(arba-network-monitor에서 필요한 부분을 옮겨 옴)
- `assets/`: 육지 지도(world-atlas, 라이선스 파일 포함)
