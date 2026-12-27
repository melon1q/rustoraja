# beatoraja Rust 포팅

beatoraja의 Java 코드를 의존성이 적은 파일부터 Rust로 옮기는 크레이트입니다. 아직 단독으로 실행되는
프로그램이 아니라 라이브러리이며, Java 원본(`src/`)은 그대로 두었고 실제 앱은 계속 Java로 빌드됩니다.
외부 크레이트는 쓰지 않습니다.

## 테스트

```sh
cargo test
```

- 단위 테스트: 기존 Java 테스트 중 이식된 클래스만으로 돌릴 수 있는 부분을 옮긴 것과 추가 테스트
- `tests/golden_parity.rs`: Java 원본을 실행해 기록한 결과(`tests/golden/`)를 같은 순서로 재생하며 비교

`cargo test`에는 Java가 필요 없습니다. Java 원본이 바뀌었을 때만 JDK 17 이상에서 기록을 다시 만듭니다.

```sh
./parity/generate.sh
```

실수 결과는 비트 단위로 비교합니다. 단, `sin`/`cos`/`pow`/`exp`를 쓰는 `Equalizer`와 `OutputLimiter`는
OS의 수학 라이브러리에 따라 마지막 비트가 다를 수 있어 Linux x86_64 이외에서는 1e-6 오차를 허용합니다.

## 이식한 파일 (30개)

`src/bms/player/beatoraja/` 기준입니다. Rust 모듈 구성은 Java 패키지를 따릅니다.

| 패키지 | Java 클래스 |
| --- | --- |
| (루트) | `BMSPlayerMode` `ClearType` `PlayerInformation` `Resolution` `Validatable` |
| `audio` | `AudioBus` `EffectTarget` `EffectType` `Equalizer` `EqualizerSettings` `OutputLimiter` |
| `input.mouse` | `MouseCoordinates` `MouseMotionQueue` `MouseScratchGeometry` `MouseScratchPosition` |
| `ir` | `IRAccount` `IRFavoriteUpdate` `IRPlayerData` `IRResponse` `IRSubmissionResponse` `IRVersionInfo` `SimpleIRResponse` |
| `pattern` | `PatternModifyLog` |
| `play` | `NotePositionSmoother` `NoteVisibility` `PulsusNoteRules` |
| `preview` | `PreviewClock` |
| `select` | `RandomStageData` |
| `skin` | `FloatFormatter` |
| `song` | `SongReview` |

## Java와 다르게 표현한 부분

- `null`이 될 수 있는 값은 `Option`, 생성자 예외는 `Result`(`IrFavoriteUpdate::new`)입니다.
- `Validatable::validate`는 `&mut self`를 받습니다. Java 구현들이 검증하면서 필드를 고치기 때문입니다.
- `Equalizer`의 `volatile` 설정은 `EqualizerSettingsHandle`로 다른 스레드에서 바꿉니다. 믹서 스레드는 잠금을
  기다리지 않으며, 쓰기와 겹치면 이전 설정으로 한 번 더 처리합니다.
- `instanceof IRSubmissionResponse` 검사는 `IrResponse::is_outcome_unknown`입니다.
- `MouseMotionQueue.drain()`이 `long` 하나에 묶어 주던 합계는 `drain_sum()`이 `(x, y)`로 돌려줍니다.
- `IrAccount`의 `Debug` 출력에는 비밀번호가 나오지 않습니다.
