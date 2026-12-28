# IP Changer

Windows에서 이더넷 어댑터의 IP를 프리셋 12개로 바꾸는 프로그램입니다. 이 저장소에는 두 버전이 있습니다.

| | v2 (Python) | v3 (Rust) |
|---|---|---|
| 폴더 | [`v2-python/`](v2-python/) | [`v3-rust/`](v3-rust/) |
| 상태 | 릴리스된 버전 | 새로 만든 버전. **실제 PC에서 확인 중** |
| 언어, 화면 | Python, ttkbootstrap | Rust, Slint |
| 어댑터 조회 | PowerShell | Windows API와 레지스트리 |
| IP 변경 | PowerShell | `netsh` 한 번. 결과가 다르면 PowerShell로 다시 시도 |
| 상주 프로세스 | 앱과 PowerShell | 앱 하나 |
| 화면 구성 | 수동 설정 탭, 프리셋 탭 | 어댑터, 현재 IP, 입력란, 프리셋이 한 화면 |
| 실행 파일 | `v2-python/dist/IPChanger.exe` | `v3-rust/dist/IPChanger.exe` |
| 파일 크기 | 14.6MB | 7.9MB |
| 창 크기 | 398×596 | 416×597 |
| 실행 후 창이 뜰 때까지 | 1.8초 | 0.05초 |
| 고정 IP 적용 | 0.62초 | 0.15초 |
| DHCP로 설정 변경 | 1.3초 | 0.1초 |
| 메모리 | 241MB | 6MB |

속도와 메모리는 GitHub의 Windows Server 2025에서 가상 어댑터로 잰 중앙값입니다. 고정 IP 적용은 두 번 쟀고, v2가 3.3초까지 느려진 두 번째 결과는 뺐습니다. 실제 PC에서는 다를 수 있습니다. v3는 새 IP가 현재 대역과 같으면 중복 확인에 최대 0.25초를 더 씁니다. DHCP 시간에는 공유기에서 주소를 받는 시간이 들어 있지 않습니다.

v3는 GitHub의 Windows 서버에서 실행과 IP 변경을 시험했습니다. 실제 랜 카드에서는 아직 확인하지 않았으니 [확인할 항목](v3-rust/README.md#windows에서-확인할-항목)을 통과할 때까지는 v2를 함께 두세요.

## 두 버전을 함께 둘 때

- 프리셋, 설정, 변경 이력을 `%APPDATA%\IPChanger`에서 함께 씁니다. v2에서 만든 프리셋이 v3에 그대로 나오고, 반대도 같습니다.
- 동시에 실행할 수는 없습니다. 트레이에 남아 있는 버전을 먼저 종료하세요.
- 두 버전 모두 설치가 필요 없고, 실행할 때 관리자 권한을 요청합니다.

## v2 (Python)

PowerShell 세션을 켜 둔 채 명령을 보내는 방식입니다.

- 다운로드: [최신 릴리스](https://github.com/daengsik/IP_Changer/releases/latest)
- 빌드: Python 3.10 이상을 설치하고 `v2-python\build.bat`을 실행합니다.
- 사용법, 설정 키, 변경 이력: [v2-python/README.md](v2-python/README.md)

## v3 (Rust)

PowerShell을 기다리는 시간을 없애려고 처음부터 다시 만들었습니다. 기능 범위는 v2와 같습니다.

![v3 밝은 테마](v3-rust/docs/light.png)

- 실행 파일: [`v3-rust/dist/IPChanger.exe`](v3-rust/dist/IPChanger.exe) (64비트 Windows 10 이상)
- 빌드: Rust를 설치하고 `v3-rust\build.bat`을 실행합니다.
- 동작 방식, 구조, 라이선스: [v3-rust/README.md](v3-rust/README.md)

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev)
