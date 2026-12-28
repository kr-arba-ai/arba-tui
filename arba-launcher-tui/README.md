# ARBA Launcher (TUI)

ARBA TUI 프로그램을 한 메뉴에서 골라 여는 터미널 런처입니다. 전부 Rust이고 Windows 전용입니다.

![화면](docs/screenshot.png)

왼쪽 메뉴에서 고르면 오른쪽에 그 프로그램을 닮은 그림이 움직이고, Enter를 누르면 새 창으로 열립니다.
그림은 분위기를 보여주는 미리보기이며 실제 측정값이 아닙니다.

## 실행

`start.bat`을 두 번 누르면 새 Windows Terminal 창에서 열립니다. 실행 파일이 없으면 먼저 빌드합니다.
44x14보다 큰 창이 필요하고, 폭이 84칸 이상이면 미리보기가 함께 나옵니다.

| 키 | 동작 |
| --- | --- |
| `↑` `↓` `PgUp` `PgDn` `Home` `End` | 고르기. 클릭과 휠도 됨 |
| `Enter`, 고른 것을 한 번 더 클릭 | 새 창으로 열기 |
| `d` | 데모가 있으면 데모로 열기 |
| `?` | 도움말 |
| `q` `Esc` | 런처 끝내기. 연 프로그램은 그대로 있음 |

`arba-launcher.exe --list`는 프로그램과 상태를 글자로만 출력합니다.

## 상태

| 표시 | 뜻 |
| --- | --- |
| 초록 동그라미 | 열기 가능 |
| 첫 실행 때 빌드 | 완성됐지만 실행 파일이 없음. 열면 새 창에서 빌드부터 함 |
| 실행 중 | 같은 이름의 실행 파일이 켜져 있음 |
| 개발 중 | 폴더는 있지만 완성 전이라 열리지 않음 |
| 예정 | 아직 폴더가 없음 |
| start.bat 없음 | 완성으로 적혀 있지만 폴더에 `start.bat`이 없음 |

## 프로그램 추가와 관리

`programs.toml`에 한 묶음을 더하면 됩니다. 켜져 있는 런처에도 2초 안에 나오고, 다시 빌드할 필요가 없습니다.

```toml
[[program]]
folder = "arba-example-tui"   # C:\claude 아래 폴더 이름
title = "예시"
group = "작업"                # 같은 묶음끼리 이어서 적는다
scene = "globe"               # 미리보기 그림
about = "한두 줄 설명"
done = true                   # 완성 전이면 false
demo = "demo.bat"             # 선택
```

- 폴더에 `start.bat`이 있어야 열립니다. 실행 파일 이름은 그 폴더의 `Cargo.toml`에서 읽습니다.
- 목록에 없는 `arba-*-tui` 폴더는 맨 아래 "새로 발견한 폴더"에 개발 중으로 저절로 나옵니다.
- 쓸 수 있는 그림: `globe` `network` `earth` `fish` `furnace` `planets` `matrix` `radar` `ecg` `worker` `metro` `tree` `city` `spectrum` `fireworks` `cockpit`. 다른 이름이면 기본 물결 그림이 나옵니다.
- 새 그림은 `src/scene.rs`에 함수 하나와 `SCENES`에 한 줄을 더하고 다시 빌드합니다.
- 고친 뒤 `cargo test`를 실행하면 목록의 형식, 그림 이름, 흩어진 묶음을 검사합니다.

## 구조

- `programs.toml` 프로그램 목록
- `src/catalog.rs` 목록 읽기, 상태 판단, 새 폴더 찾기
- `src/launch.rs` 프로그램 열기, 2초마다 목록과 실행 여부 확인
- `src/scene.rs` 미리보기 그림
- `src/ui.rs` 화면 배치
- `src/main.rs` 실행 옵션, 키와 마우스 입력, 프레임 반복
