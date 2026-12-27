# beatoraja Rust 포팅

beatoraja의 Java 코드를 의존성이 적은 파일부터 Rust로 옮기는 크레이트입니다. 아직 단독으로 실행되는
프로그램이 아니라 라이브러리이며, Java 원본(`src/`)은 그대로 두었고 실제 앱은 계속 Java로 빌드됩니다.
외부 크레이트는 쓰지 않습니다.

## 테스트

```sh
cargo test
```

- 단위 테스트: 기존 Java 테스트 중 이식된 클래스만으로 돌릴 수 있는 부분을 옮긴 것과 추가 테스트
- `tests/golden_parity/`: Java 원본을 실행해 기록한 결과(`tests/golden/`)를 같은 순서로 재생하며 비교
- `tests/angolmois_reference.rs`: `AngolmoisEngine`을 원본 C 코드(`test/resources/play/angolmois/reference.c`)와
  프레임마다 비교. 이 테스트만 C 컴파일러(`cc` 또는 환경 변수 `CC`)가 필요합니다.

`cargo test`에는 Java가 필요 없습니다. Java 원본이 바뀌었을 때만 JDK 17 이상에서 기록을 다시 만듭니다.

```sh
./parity/generate.sh
```

실수 결과는 비트 단위로 비교합니다. 예외는 `sin`/`cos`/`pow`/`exp`/`tanh`의 구현 차이뿐입니다.

- 이 함수를 쓰는 오디오 처리는 OS의 수학 라이브러리에 따라 마지막 비트가 다를 수 있어 Linux x86_64 이외에서는
  1e-6 오차를 허용합니다.
- `KeyDensityRegistry`의 밀도는 어디서나 상대 오차 1e-12를 허용합니다. JVM의 `Math.exp`와 Rust의 `exp`는 입력
  약 400개 중 1개에서 마지막 비트가 다르고, 밀도는 그 결과를 계속 누적하기 때문입니다.

## 이식한 파일 (42개)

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
