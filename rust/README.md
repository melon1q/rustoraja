# beatoraja Rust 포팅

beatoraja의 Java 코드를 Rust로 옮기는 크레이트입니다. Rust 라이브러리와 SDL2 기반 네이티브 실행 파일을 포함합니다.
외부 크레이트는 창·오디오 출력, 차트 디코딩, SQLite, Lua, 이미지 및 오디오 처리 등에 사용합니다.

## 네이티브 실행 (Windows)

Rustup, Visual Studio C++ 빌드 도구, CMake가 필요합니다. SDL2는 Cargo가 소스에서 빌드하고 정적으로 링크합니다.
Ninja가 있으면 Windows 빌드 스크립트에서 자동으로 사용합니다.

저장소 루트에서 다음 명령을 실행합니다.

```powershell
.\rust\build-native.ps1
.\rust\target\release\rustoraja.exe
```

런처에서 Java 런처의 설정 대부분을 바꾸고(예외는 아래 이식 상태 참고) 곡 하나를 직접 실행할 수도 있습니다. 창을 닫아도 설정이 저장됩니다.
`--game`은 런처를 건너뛰고 `-a`, `-p`, `-r1`~`-r4`와 차트 경로는 자동 연주, 연습, 리플레이를 시작합니다.
`--root PATH`로 `skin`, `font` 등 게임 자원이 있는 디렉터리를 지정할 수 있습니다.

```powershell
.\rust\target\release\rustoraja.exe --game
.\rust\target\release\rustoraja.exe -a "D:\BMS\song.bms"
.\rust\build-native.ps1 -SmokeTest
```

스모크 테스트는 SDL의 더미 창/오디오를 사용하며 임시 프로필에서 런처, 선곡, 키 설정, 스킨 설정,
테스트 차트의 플레이 및 결과 화면을 실행하고, 서버 없는 가짜 IR에 점수가 한 번만 전송되고 결과 화면에서 반응이 조회되는지 확인합니다. 런처는 모든 페이지를 그리고 주요 위젯을 직접 조작해 봅니다.
환경 변수 `RUSTORAJA_SMOKE_PREVIEW`에 폴더를 지정하면 런처 화면을 PNG로 저장합니다.
BGA 영상은 PATH에 `ffmpeg`와 `ffprobe`가 있을 때 비동기로 디코딩합니다. 이미지 BGA는 별도 설치 없이 사용 가능합니다.

### IR

IR은 Java로 만든 기존 IR 플러그인(JAR)을 그대로 사용합니다. 게임 자원이 있는 디렉터리의 `ir` 폴더에 JAR을 넣으면 시작할 때
찾아서 런처의 IR 페이지에 표시합니다. 폴더에 JAR이 없으면 Java를 실행하지 않습니다.

- 실행에는 Java 17 이상이 필요합니다. `jre` 폴더, `JAVA_HOME`, `PATH` 순서로 찾습니다.
- 플러그인은 `rustoraja.exe` 옆의 `ir-worker.jar`가 별도 프로세스에서 실행합니다. `build-native.ps1`이 `src`의 Java 코드와
  `ir-worker` 폴더의 대체 클래스로 함께 만들며, JDK 17 이상이 없으면 경고만 하고 넘어갑니다.
  따로 만들 때는 `.\rust\ir-worker\build.ps1 -Output .\rust\target\release\ir-worker.jar`를 사용합니다.
- 플러그인은 사용자 권한으로 실행되므로 신뢰할 수 있는 것만 넣으세요.
- 플러그인이 beatoraja의 버전이나 파일을 확인해 접속을 거부할 수 있습니다. 이런 확인은 우회하지 않습니다.

라이브러리만 빌드하려면 `cargo test --manifest-path rust/Cargo.toml --no-default-features`를 사용합니다.

## 현재 이식 상태

기존 커밋 `1c830fce` 기준으로 다음 영역의 Rust 구현이 있습니다. 각 영역은 실제 기기에서 실행 검증이 필요한 부분을 포함합니다.

| 영역 | 구현 범위 |
| --- | --- |
| 차트 및 플레이 | BMS/bmson 파싱, 패턴 변형, 판정, 게이지, 리플레이, 연습, 플레이 화면 |
| 데이터 | 설정, 곡·점수·리뷰 DB, 난이도표, 코스, IR·라이벌 |
| 화면 | 선곡, 결정, 플레이, 결과, 키 설정, 스킨 설정 및 메인 컨트롤러 |
| 오디오 | 디코딩, 믹싱, 이펙트, 타임 스트레치, 오디오 드라이버 인터페이스 |
| 스킨 | 공통 객체, 그래프, 텍스트, JSON/Lua 로더 및 Lua API |
| LR2 스킨 | 헤더, 조건/포함 명령, 이미지·폰트·숫자·버튼·슬라이더·게이지, 선곡 바, 플레이 노트/판정/BGA, 결과 그래프, 캐릭터 로더 |

`skin::load`에서 `.lr2skin`, `.json`, `.luaskin` 확장자에 맞는 로더를 선택합니다.
LR2 로더는 그림, 글꼴 및 명령을 논리적인 스킨 객체로 변환합니다. 실제 LR2 스킨의 화면별 표시와 입력 동작은
추가적인 비교 검증이 필요합니다.

키 설정 화면(`configuration::KeyConfiguration`)은 키보드·마우스 스크래치·컨트롤러·MIDI 할당, 단축키 편집, LR2 스킨의
키 테스트 패널을 지원하며, 스킨이 화면이나 단축키 편집을 그리지 않으면 글자로 대신 그립니다.
스킨 설정 화면(`configuration::SkinConfiguration`)은 스킨 선택과 옵션·파일·오프셋·수치 편집을 지원합니다.
선택한 스킨은 미리 준비한 곡과 기록으로 움직이는 데모로 보여 줍니다. F7 처음부터, F8 일시 정지, F9/F10 5초 앞뒤로,
F11 시나리오(미스가 섞인 플레이, 폐점 등) 전환입니다. 데모는 소리를 내지 않고 설정·기록·파일을 바꾸지 않습니다.

프랙티스와 오토플레이 중에는 F12로 스킨 조정 패널(`play::skin_adjustment`, `native::skin_panel`)을 엽니다. 노트와 전체 화면의
오프셋은 바로 보이고, 옵션과 파일은 저장하면 다음 프랙티스나 오토플레이에서 적용됩니다. 프랙티스를 시작하기 전에는
`Apply & Preview`로 바로 적용하거나 같은 종류의 다른 스킨으로 바꿀 수 있습니다. F12, Esc, `Cancel`은 저장하지 않고 닫습니다.

선곡 화면과 결과 화면에서는 Ctrl+F8로 차분의 `ここが好き`(6가지 반응)를 고르는 패널(`ir::review_editor`, `native::review_panel`)을 엽니다.
첫 번째 IR의 `Sync reactions to Primary IR`을 켜고 로그인해야 하며, 서버가 확인한 상태만 바꿀 수 있습니다. 통신에 실패하면 다시 조회할
때까지 바꿀 수 없습니다.
왼쪽 Ctrl은 기본 스크래치 키라서 누르는 순간 선곡이 한 칸 움직일 수 있습니다(Java와 같음). 오른쪽 Ctrl을 쓰거나 단축키를 바꾸세요.

런처(`native::launcher`)는 리소스·난이도표, 플레이 옵션, 스킨, 입력, 비디오, 오디오, 선곡, IR, OBS, Discord, 스트림,
외부 도구, 기타 설정과 로컬 난이도표 편집기를 제공합니다. 곡 DB 갱신은 설정을 고치는 동안 뒤에서 진행되고, 그 사이에
게임을 시작하면 남은 갱신을 게임이 이어서 합니다. 다음 설정은 네이티브 실행 파일에서 효과가 없어 런처에 표시하지 않으며,
설정 파일의 값은 그대로 둡니다: IME 브리지(항상 SDL과 Windows의 기능을 사용), 스킨 이미지 캐시(CIM), NVIDIA Wayland 우회,
컨트롤러 백엔드.
소리는 항상 SDL로 내므로 오디오 드라이버 종류는 저장할 때 AudioDevice로 바뀝니다.
플러그인이 없는 IR의 계정은 IR 페이지에서 편집할 수 없지만 설정에서 지우지도 않습니다.

Windows에서는 화면 배율과 관계없이 실제 픽셀로 그립니다(`native::display_scale`). 게임 창의 크기는 Java 버전처럼 픽셀 단위라 배율을
적용하지 않고, 런처와 게임 안의 패널만 배율에 맞춰 키웁니다. 창에 다 들어가지 않으면 덜 키웁니다.

마우스 스크래치는 Java 버전과 같은 방식(Ver. 2, Ver. 1)으로 마우스가 움직인 거리를 모아 판정합니다. 계속 한쪽으로 돌릴 수 있도록
켜져 있는 동안 커서를 창 중앙 근처에 붙잡아 두므로, 마우스로 화면을 조작할 수 없습니다. 검색 입력창이나 조정 패널을 열거나 다른 창으로
옮기면 풀립니다. Wayland에서는 커서를 옮길 수 없어 화면 가장자리에서 멈춥니다. 플레이 중에는 5초 동안 움직이지 않은 커서를 숨깁니다.

선곡 화면의 검색(기본 0 키)과 스킨의 문자 입력란(`input::text_editor`, `native::text_field`)은 커서 이동, Shift와 드래그 선택,
Ctrl+A/C/X/V를 지원하고, IME로 조합 중인 글자를 밑줄로 보여 줍니다. 스킨의 입력란은 그 자리에서 편집하며, 바깥을 클릭하면
확정됩니다. IME는 입력하는 동안에만 게임 창에 연결하므로(`native::ime`) 플레이 중에는 한글 모드여도 글자를 조합하지 않습니다.
기본 글꼴에는 한글이 없습니다. 없는 글자는 `font` 폴더에 넣은 다른 글꼴(`.ttf`, `.otf`)로 그리고, 그중 한글 글꼴이 없으면
Windows에서는 맑은 고딕, 굴림, 바탕 순으로 대신 씁니다(Java 버전에는 없는 동작).
SDL2의 제한으로 한 번에 조합하는 글자가 31바이트를 넘으면 조합 중에는 뒷부분이 보이지 않습니다. 확정되는 글자에는 영향이 없습니다.

선곡 화면은 선곡 BGM과, 차트에 지정된(`#PREVIEW`) 프리뷰 음악을 재생합니다. 프리뷰 파일이 없는 곡은
BMSBrewer 같은 외부 도구로 만들어 재생할 수 있습니다. `tools/<id>/tool.json`에 도구를 설치하고 런처의 External Tools에서
`Preview generator`를 고르면 켜집니다. 기본값은 사용하지 않는 상태입니다. 만든 프리뷰는 `cache/<id>`에 저장하며 Java 버전의
캐시와 형식이 같습니다. 같은 폴더의 차트는 프리뷰 하나를 함께 쓰고, zip·rar 안의 곡은 차트와 음원만 잠시 풀었다가 지웁니다.
Java 버전의 진단용 `BMS_PREVIEW_TIMING`과 `beatoraja.preview.closeOnLeave`는 지원하지 않습니다.

네이티브 호스트는 SDL2 렌더러, PCM 오디오 출력, 키보드·SDL 조이스틱·Windows MIDI 입력과 FFmpeg 영상 재생을 연결합니다.
런처와 독립 실행 진입점이 구현되었으며, 전문 컨트롤러의 아날로그 입력 정밀도, 기존 셰이더와의 픽셀 단위 동등성,
실제 IR 서버 접속 및 실제 연주 검증은 추가 작업이 필요합니다.

## 테스트

```sh
cargo test
```

- 단위 테스트: 기존 Java 테스트 중 이식된 클래스만으로 돌릴 수 있는 부분을 옮긴 것과 추가 테스트
- `tests/golden_parity/`: Java 원본을 실행해 기록한 결과(`tests/golden/`)를 같은 순서로 재생하며 비교
- `tests/angolmois_reference.rs`: `AngolmoisEngine`을 원본 C 코드(`test/resources/play/angolmois/reference.c`)와
  프레임마다 비교. 이 테스트만 C 컴파일러(`cc` 또는 환경 변수 `CC`)가 필요합니다.
- `tests/java_ir.rs`: Java로 쓴 예제 IR 플러그인을 빌드해 로그인, 점수 조회와 전송을 확인. 환경 변수 `BEATORAJA_IR_WORKER`에
  `ir-worker.jar`의 경로를 지정하고 JDK를 `PATH`에 넣었을 때만 실행합니다.

`cargo test`에는 Java가 필요 없습니다. Java 원본이 바뀌었을 때만 JDK 17 이상에서 기록을 다시 만듭니다.

```sh
./parity/generate.sh
```

실수 결과는 비트 단위로 비교합니다. 예외는 `sin`/`cos`/`pow`/`exp`/`tanh`의 구현 차이뿐입니다.

- 이 함수를 쓰는 오디오 처리는 OS의 수학 라이브러리에 따라 마지막 비트가 다를 수 있어 Linux x86_64 이외에서는
  1e-6 오차를 허용합니다.
- `KeyDensityRegistry`의 밀도는 어디서나 상대 오차 1e-12를 허용합니다. JVM의 `Math.exp`와 Rust의 `exp`는 입력
  약 400개 중 1개에서 마지막 비트가 다르고, 밀도는 그 결과를 계속 누적하기 때문입니다.

## 초기 이식 목록 (42개)

`src/bms/player/beatoraja/` 기준입니다. Rust 모듈 구성은 Java 패키지를 따릅니다.

| 패키지 | Java 클래스 |
| --- | --- |
| (루트) | `BMSPlayerMode` `ClearType` `PlayerData` `PlayerInformation` `Resolution` `Validatable` |
| `audio` | `AudioBus` `AudioEffect` `EffectParameters` `EffectSettings` `EffectSlot` `EffectTarget` `EffectType` `Equalizer` `EqualizerSettings` `OutputLimiter` |
| `input.controller` | `ControllerEventQueue` |
| `input.mouse` | `MouseCoordinates` `MouseMotionQueue` `MouseScratchGeometry` `MouseScratchPosition` |
| `ir` | `IRAccount` `IRFavoriteUpdate` `IRPlayerData` `IRResponse` `IRReview` `IRReviewState` `IRSubmissionResponse` `IRVersionInfo` `SimpleIRResponse` |
| `pattern` | `PatternModifyLog` |
| `play` | `AngolmoisEngine` `JudgeProperty` `KeyDensityRegistry` `KeyPressLog` `NotePositionSmoother` `NoteVisibility` `PulsusNoteRules` |
| `preview` | `PreviewClock` |
| `select` | `RandomStageData` |
| `skin` | `FloatFormatter` |
| `song` | `SongReview` |

## Java와 다르게 표현한 부분

- `null`이 될 수 있는 값은 `Option`, 생성자 예외는 `Result`(`IrFavoriteUpdate::new`, `IrReview::new`)입니다.
- `Validatable::validate`는 `&mut self`를 받습니다. Java 구현들이 검증하면서 필드를 고치기 때문입니다.
- `Equalizer`의 `volatile` 설정은 `EqualizerSettingsHandle`로 다른 스레드에서 바꿉니다. 믹서 스레드는 잠금을
  기다리지 않으며, 쓰기와 겹치면 이전 설정으로 한 번 더 처리합니다.
- `instanceof IRSubmissionResponse` 검사는 `IrResponse::is_outcome_unknown`입니다.
- `MouseMotionQueue.drain()`이 `long` 하나에 묶어 주던 합계는 `drain_sum()`이 `(x, y)`로 돌려줍니다.
- `IrAccount`의 `Debug` 출력에는 비밀번호가 나오지 않습니다.
- 없음을 뜻하던 `Long.MIN_VALUE`, `-1`, `NaN` 반환값도 `Option`입니다. 판정 폭은 `{하한, 상한, ...}` 배열 대신
  `[하한, 상한]`의 목록입니다.
- `KeyPressLog`는 판정 스레드가 쓰는 `KeyPressRecorder`와 렌더 스레드가 가지는 본체로 나뉩니다. 큐는 `volatile`
  대신 `Mutex`이고, 렌더 스레드는 버퍼를 맞바꾸는 동안만 잠급니다.
- `KeyPressLog::epoch`는 모든 로그에서 겹치지 않는 값입니다. Java의 `KeyDensityRegistry`는 로그 객체가 같은지도 함께
  비교했지만, Rust에서는 이 값만 비교합니다.
- `KeyDensityRegistry`에 등록하면 객체 대신 `DensityId` 등을 돌려주고, 값은 레지스트리에서 읽습니다.
- `AngolmoisEngine`의 `listener`는 필드가 아니라 `advance`의 인자입니다. `ChartObject`는 `Note` 대신 원래 배열의
  위치(`source`)를 가집니다. 늦은 입력과 끝이 없는 롱노트는 예외 대신 `Result`의 오류입니다.

원본에서 예외가 나는 두 경우는 정상 처리합니다. 나머지 동작은 같습니다.

- `AngolmoisEngine`: 채점할 노트가 없는 차트에서 지뢰를 밟으면 Java는 0으로 나누기 예외가 납니다.
- `AudioEffect.readDelay`: 읽을 위치가 반올림으로 버퍼 길이와 같아지면 Java는 배열 범위를 벗어납니다. 극히 드뭅니다.
