# ARBA TUI

Windows 터미널에서 PC의 상태를 그림으로 보여주는 모니터 16개와, 이를 고르는 런처를 모은 저장소입니다. 모두 Rust로 작성했고 Windows 10, 11 64비트용입니다. 각 프로그램은 값을 읽기만 하며 PC 설정과 다른 프로그램의 파일을 바꾸지 않습니다.

![런처](docs/launcher.gif)

## 프로그램

런처에서 고르거나 `bin` 폴더의 실행 파일을 직접 열 수 있습니다. 폴더 이름을 누르면 키 설명과 동작 방식이 적힌 README로 이동합니다.

| 프로그램 | 실행 파일 | 표시하는 것 | 필요한 것 |
| --- | --- | --- | --- |
| [리소스 모니터](arba-resource-monitor-tui) | `arba-monitor.exe` | 지구본을 가운데 두고 CPU, 메모리, GPU, 디스크, 네트워크, 프로세스 | 온도와 전력은 NVIDIA GPU |
| [프로세스 모니터](arba-process-monitor-tui) | `arba-procmon.exe` | 프로세스를 수족관의 물고기로 표시. 크기는 메모리, 열기는 CPU | |
| [GPU 모니터](arba-gpu-monitor-tui) | `arba-gpumon.exe` | 온도, 전력, 사용률, 비디오 메모리, GPU를 쓰는 앱 | 온도와 전력은 NVIDIA GPU. `--demo`로 가짜 값 |
| [디스크 모니터](arba-disk-monitor-tui) | `arba-diskmon.exe` | 폴더별 용량을 행성 크기로 표시 | 관리자 권한이면 읽지 못하는 폴더가 줄어듦 |
| [이벤트 로그 모니터](arba-eventlog-monitor-tui) | `arba-eventmon.exe` | Windows 오류, 경고, 앱 충돌 | `--demo`로 가짜 이벤트 |
| [네트워크 모니터](arba-network-monitor-tui) | `arba-netmon.exe` | 연결 상대를 지구본 위의 선으로 표시, 앱별 속도 | 앱별 속도는 관리자 권한. 위치 DB는 아래 참고 |
| [보안 모니터](arba-security-monitor-tui) | `arba-secmon.exe` | 새로 열린 포트, 처음 보는 연결, 새 시작 프로그램을 레이더에 표시 | 위치 DB는 아래 참고 |
| [서버 상태 모니터](arba-server-monitor-tui) | `arba-server-monitor.exe` | 지정한 주소의 응답 시간과 장애를 심전도로 표시 | 감시할 주소는 `servers.toml`에 작성. `--demo`로 가짜 서버 |
| [Claude 작업 모니터](arba-claude-monitor-tui) | `arba-tower.exe` | Claude Code 세션마다 캐릭터가 하는 일 | Claude Code의 세션 기록. 기본 프로젝트 폴더는 `C:\claude`이며 다른 폴더는 인자로 지정 |
| [Claude 노선도](arba-claude-metro-tui) | `arba-metro.exe` | Claude Code 세션을 노선도 위의 열차로 표시 | Claude Code의 세션 기록. `--demo`로 가짜 열차 |
| [Git 모니터](arba-git-monitor-tui) | `arba-git-monitor.exe` | 커밋과 저장하지 않은 변경을 나무로 표시 | Git |
| [사용 시간 모니터](arba-usage-monitor-tui) | `arba-usage.exe` | 앱별 사용 시간을 도시의 낮과 밤으로 표시 | `--demo`로 예시 데이터 |
| [오디오 모니터](arba-audio-monitor-tui) | `arba-audiomon.exe` | 재생 중인 소리의 스펙트럼과 파형 | `--demo`로 가상 신호 |
| [날씨·지진 모니터](arba-earth-monitor-tui) | `arba-earth.exe` | 지구본 위의 실시간 날씨와 지진 | 인터넷 |
| [화면 보호기 모음](arba-screensaver-tui) | `arba-saver.exe` | 우주, 비, 불꽃, 수족관, 매트릭스, AI 친구들 | |
| [통합 관제 화면](arba-dashboard-monitor-tui) | `arba-dashboard.exe` | 위 모니터들의 핵심 수치를 한 화면에 표시 | 인터넷(날씨, 지진). `--demo`로 가짜 값 |
| [런처](arba-launcher-tui) | `arba-launcher.exe` | 위 프로그램을 목록에서 골라 새 창으로 실행 | |

## 화면

![통합 관제 화면](docs/dashboard.gif)

통합 관제 화면 (`--demo`)

| | |
| --- | --- |
| ![GPU 모니터](docs/gpu.gif) | ![오디오 모니터](docs/audio.gif) |
| GPU 모니터 (`--demo`) | 오디오 모니터 (`--demo`) |
| ![Claude 노선도](docs/metro.gif) | ![서버 상태 모니터](docs/server.gif) |
| Claude 노선도 (`--demo`) | 서버 상태 모니터 (`--demo`) |
| ![이벤트 로그 모니터](docs/eventlog.gif) | ![사용 시간 모니터](docs/usage.gif) |
| 이벤트 로그 모니터 (`--demo`) | 사용 시간 모니터 (`--demo`) |
| ![날씨·지진 모니터](docs/earth.gif) | ![리소스 모니터](docs/resource.gif) |
| 날씨·지진 모니터 | 리소스 모니터(지구본 부분만 잘라 사용) |

![화면 보호기: 우주, 비, 불꽃, 수족관](docs/saver.png)

![화면 보호기: AI 친구들, 매트릭스](docs/saver-friends.png)

프로세스, 디스크, 네트워크, 보안, Git, Claude 작업 모니터는 실제 프로세스 이름, 폴더 이름, 접속 주소, 저장소와 프로젝트 이름이 그대로 나오는 화면이라 캡처를 싣지 않았습니다.

## 설치

[릴리즈](../../releases) 페이지에서 `arba-tui-windows-x64.zip`을 받아 원하는 폴더에 풉니다. 설치 과정은 없습니다.

```text
arba-tui/
  arba-launcher.exe     런처
  programs.toml         런처에 표시할 프로그램 목록
  servers.example.toml  서버 상태 모니터 설정 예시
  bin/                  각 모니터의 실행 파일
```

`arba-launcher.exe`를 열면 목록이 나옵니다. 방향키로 고르고 `Enter`를 누르면 새 Windows Terminal 창에서 열립니다. Windows Terminal이 없으면 기본 콘솔 창에서 열리며 이때 창 크기 지정은 적용되지 않습니다.

### 요구 사항

- Windows 10 또는 11, 64비트
- 릴리즈의 실행 파일은 C 런타임을 포함하므로 Visual C++ 재배포 패키지가 필요 없습니다. 소스에서 `cargo build`로 직접 빌드하면 오디오 모니터, Claude 노선도, 통합 관제 화면을 제외하고 [Microsoft Visual C++ 재배포 가능 패키지](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist) 2015-2022 x64가 필요합니다.
- Windows Terminal 권장. 그림을 반블록 문자와 24비트 색으로 그리므로 구형 콘솔(conhost)에서는 테두리와 색이 깨질 수 있습니다.
- `NO_COLOR` 환경 변수가 설정된 터미널에서는 색을 쓰지 않는 프로그램이 있습니다. 그림이 색으로만 구성된 프로그램(GPU, 오디오, 노선도, Claude 작업 모니터)은 이 변수를 무시합니다.

### 서버 상태 모니터 설정

감시할 주소는 실행 파일과 같은 폴더(또는 그 위 폴더)의 `servers.toml`에 적습니다. 파일이 없으면 빈 목록으로 시작하고 작성 방법을 화면에 보여줍니다. `servers.example.toml`을 `servers.toml`로 복사해 주석을 풀어 사용합니다.

### 위치 DB (선택)

네트워크 모니터와 보안 모니터는 연결 상대의 나라와 회사를 [DB-IP Lite](https://db-ip.com/db/lite.php)(CC BY 4.0)에서 찾습니다. 용량 때문에 포함하지 않았습니다. `dbip-city-lite-*.mmdb`와 `dbip-asn-lite-*.mmdb`를 내려받아 압축을 푼 폴더 아래 `data/geo/`에 두면 사용하고, 없으면 위치 없이 동작합니다.

### 외부로 나가는 요청

| 프로그램 | 대상 | 내용 |
| --- | --- | --- |
| 날씨·지진 모니터, 통합 관제 화면 | Open-Meteo, USGS, NASA EONET | 날씨와 지진 조회 |
| 네트워크 모니터 | 공유기, `p`를 켠 경우 1.1.1.1 | 응답 시간 확인용 ping |
| 통합 관제 화면 | 1.1.1.1, `servers.toml`의 주소 | 응답 시간 확인용 ping과 접속 |
| 서버 상태 모니터 | `servers.toml`의 주소 | 응답 확인 |

이 PC에서 읽은 값을 외부로 보내는 프로그램은 없습니다.

## 소스에서 빌드

Rust 1.85 이상(edition 2024)이 필요합니다. 프로그램마다 독립된 Cargo 프로젝트입니다.

```powershell
cd arba-resource-monitor-tui
cargo build --release
```

각 폴더의 `start.bat`은 실행 파일이 없으면 빌드한 뒤 새 창에서 엽니다. 런처를 저장소 안에서 실행하면 같은 방식으로 형제 폴더의 `start.bat`을 호출합니다. 릴리즈 압축 파일처럼 `bin` 폴더가 런처 옆에 있으면 `programs.toml`의 `exe`와 `size` 항목으로 실행 파일을 직접 엽니다.

전체를 빌드해 압축 파일을 만드는 스크립트는 `scripts/package.ps1`입니다.

```powershell
.\scripts\package.ps1
```

결과는 `dist/arba-tui-windows-x64.zip`에 만들어집니다.

## 구조

```text
arba-*-tui/   프로그램별 Cargo 프로젝트. 폴더마다 README가 있음
docs/         이 README의 화면 캡처
scripts/      배포용 압축 파일 생성
```

## 출처

지구본의 대륙 모양은 [world-atlas](https://github.com/topojson/world-atlas)(Natural Earth 기반)를 변환한 것이며 라이선스 고지는 `arba-earth-monitor-tui/assets/LICENSE-world-atlas.txt`에 있습니다. 날씨는 [Open-Meteo](https://open-meteo.com), 지진은 [USGS](https://earthquake.usgs.gov), 태풍과 폭풍은 [NASA EONET](https://eonet.gsfc.nasa.gov) 자료입니다.
