# IP Changer v3 (Rust)

Windows 이더넷 어댑터의 IP를 바꾸는 네이티브 프로그램입니다. v2와의 차이는 [저장소 README](../README.md)에 있습니다.

| 밝은 테마 | 어두운 테마 |
|---|---|
| ![밝은 테마](docs/light.png) | ![어두운 테마](docs/dark.png) |

화면은 가상 어댑터로 찍었습니다. 상태줄의 소요 시간은 실제 성능이 아닙니다.

## 사용법

1. 맨 위의 어댑터 이름을 눌러 어댑터를 고릅니다. 목록 오른쪽의 스위치로 어댑터를 켜거나 끕니다. 케이블을 꽂거나 뽑으면 상태가 저절로 바뀝니다.
2. 프리셋을 누르면 바로 적용됩니다. 지금 쓰는 프리셋은 초록색으로 표시됩니다.
3. 직접 입력하려면 화면의 값을 눌러 고칩니다. 값을 바꾸면 **취소**와 **적용** 버튼이 나옵니다. `Enter`로 적용하고 `Esc`로 취소합니다.
4. 자동 할당으로 돌아가려면 IP 옆의 스위치에서 **DHCP**를 누릅니다.
5. 직전 설정으로 돌아가려면 **되돌리기**를 누릅니다. 옆에 돌아갈 설정이 표시됩니다.

- 프리셋 편집: 프리셋에 마우스를 올리면 나오는 연필 아이콘 또는 `F2`
- 새로고침: 오른쪽 위 설정 메뉴 또는 `F5`
- 서브넷 마스크는 `255.255.255.0`, `/24`, `24` 중 어느 형식으로 넣어도 됩니다.
- 프리셋의 DNS를 비워 두면 어댑터의 기존 DNS를 유지합니다. 위쪽 칸의 DNS를 비우고 적용하면 DNS를 지웁니다.
- 창을 닫을 때의 동작과 테마는 오른쪽 위 설정 버튼에서 바꿉니다.

## 동작 방식

| 작업 | 방법 |
|---|---|
| 어댑터 조회 | `GetAdaptersAddresses`, SetupAPI, 레지스트리 |
| 변경 감지 | `NotifyIpInterfaceChange`, `NotifyUnicastIpAddressChange` |
| 고정 IP 적용 | `netsh -f` 한 번으로 IP, 게이트웨이, DNS를 함께 변경 |
| 어댑터 켜기, 끄기 | SetupAPI |
| IP 중복 확인 | 새 IP가 현재 대역에 있을 때만 250ms ping |

적용한 뒤에는 설정을 다시 읽어 요청한 값과 비교합니다. 값이 다르면 v2의 PowerShell 절차로 한 번 더 시도하고, 그래도 다르면 원인과 해결 방법을 보여 줍니다.

DHCP로 바꾼 뒤에는 주소를 받을 때까지 기다립니다. 4초가 지나면 다시 요청하고, 9초가 지나면 어댑터를 재시작하며, 20초가 지나면 실패로 알립니다.

## 데이터

모두 `%APPDATA%\IPChanger`에 있습니다.

| 파일 | 내용 |
|---|---|
| `preset.json`, `preset.json.bak` | 프리셋과 백업. v2와 공유 |
| `config.json` | 설정. v3 전용 키는 `v3_`로 시작 |
| `history.json` | 최근 변경 50건. v2와 공유 |
| `error.log` | 실패한 작업의 상세 내용 |
| `timing.log` | 조회와 적용에 걸린 시간 |

프리셋 파일이 손상되면 `preset.json.broken`으로 옮기고 백업에서 복구합니다.

## 빌드

1. [rustup](https://rustup.rs)으로 Rust 1.92 이상을 설치합니다.
2. Visual Studio Build Tools에서 **C++를 사용한 데스크톱 개발**을 설치합니다. 링커와 Windows SDK가 여기에 들어 있습니다.
3. `build.bat`을 실행합니다. 결과는 `dist\IPChanger.exe`입니다.

`dist`에 들어 있는 실행 파일은 GitHub Actions의 Windows에서 `build.bat`으로 만들었습니다. Linux에서 `x86_64-pc-windows-gnu` 대상으로 만든 EXE는 실제 Windows에서 시작하자마자 종료되므로 배포하지 마세요.

테스트는 `cargo test --lib`로 실행합니다. Windows가 아닌 곳에서는 가상 어댑터로 화면이 뜹니다.

## Windows에서 확인할 항목

GitHub Actions의 Windows Server에서 다음을 확인했습니다. IP 변경은 가상 어댑터로 시험했습니다.

- [x] 실행과 화면 표시 (Windows Server 2022, 2025)
- [x] 고정 IP, 게이트웨이, DNS 적용
- [x] DHCP로 설정 변경
- [x] 다른 어댑터가 같은 IP를 갖고 있거나, 그 어댑터가 꺼져 있을 때 적용
- [x] 어댑터 끄기와 켜기

다음은 실제 PC에서 확인해야 합니다.

- [ ] 랜 카드에서 프리셋 적용
- [ ] 케이블을 뽑은 상태에서 프리셋을 적용한 뒤 연결
- [ ] DHCP로 전환한 뒤 공유기에서 주소를 받는지
- [ ] 뽑아 둔 USB 어댑터가 같은 IP를 갖고 있을 때 적용
- [ ] 트레이 메뉴에서 프리셋 적용
- [ ] 한글 프리셋 이름 입력
- [ ] `timing.log`의 적용 시간을 v2와 비교

위 시험은 저장소의 Actions 탭에서 **v3 on Windows**로 다시 실행할 수 있습니다.

## 구조

```
v3-rust/
├── src/
│   ├── main.rs, app.rs    # 시작, 화면과 작업 연결
│   ├── worker.rs          # 네트워크 작업 스레드
│   ├── model.rs           # 어댑터, 설정 값, 입력 검증
│   ├── diagnose.rs        # 오류 분류와 안내 문구
│   ├── store.rs           # 프리셋, 설정, 이력, 로그
│   ├── shell.rs           # 중복 실행, 제목 표시줄, 창 위치
│   └── net/               # Windows 구현, netsh 스크립트, 가상 어댑터
├── ui/                    # Slint 화면
├── assets/                # 아이콘, 글꼴, 매니페스트
├── tools/                 # 글꼴, 아이콘, ICU 데이터 생성 스크립트
└── vendor/                # 줄바꿈 사전을 뺀 ICU 데이터
```

## 라이선스 표기

- 화면: [Slint](https://slint.dev), Royalty-free Desktop, Mobile, and Web Applications License 2.0
- 글꼴: [Pretendard](https://github.com/orioncactus/pretendard)를 줄이고 이름을 바꾼 IPChanger Sans, SIL Open Font License 1.1 ([전문](assets/fonts/OFL.txt))
- 아이콘: [Lucide](https://lucide.dev), ISC License
- 줄바꿈 데이터: [ICU4X](https://github.com/unicode-org/icu4x), Unicode License v3 ([전문](vendor/icu_segmenter_data/LICENSE)). 용량을 줄이려고 중국어·일본어·태국어·라오어·크메르어·미얀마어 사전을 뺐습니다.

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev)
