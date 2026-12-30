# Эшкакон

Настольная мнемосхема водоснабжения на Rust и Iced. В приложении можно воспроизводить показания, смотреть журнал и архив, формировать ведомости и выгружать их в PDF, XLSX и CSV. Для разработки есть программный эмулятор ЭЛЕС-320 и сборщик с отдельной базой SQLite.

[Запуск стенда](docs/integration.md) · [Сборщик показаний](docs/collector.md) · [Сбор журналов DOM2000 на Windows](docs/collect-logs.md) · [Импорт и сверка](tools/archive/README.md)

![Мнемосхема с имитацией промывки фильтра № 9](docs/simulation.png)

## Быстрый запуск без оборудования

Нужны Rust с Cargo (в манифестах указан минимум 1.90) и Python 3.10+ со стандартной библиотекой. На Windows используйте инструменты сборки MSVC с Windows SDK и замените `python3` на `py -3`. Запускайте команды из корня проекта.

```sh
python3 tools/archive/prepare_demo.py
cargo run --locked
```

Подготовка создаёт в `data/` две базы. Первая содержит 43 200 минут имитации за июнь 2025 года. Вторая содержит три завершённых сеанса эмулятора, в том числе два пропущенных блока с неверной контрольной суммой. Повторный запуск проверяет уже созданные примеры и не перезаписывает их.

- **Имитация.** Откройте «Архив» и выберите 15 июня, 10:03. На мнемосхеме будет видна промывка фильтра № 9. Пробел запускает или приостанавливает воспроизведение.
- **Эмулятор.** Нажмите F2 и выберите «Эмулятор ЭЛЕС-320» либо выполните `cargo run --locked -- --emulator`. Два профиля записывают показания в отдельную пользовательскую базу без обращения к последовательным портам.
- **База сборщика.** Для просмотра готового примера выполните `cargo run --locked -- --eles-db data/eles-example.sqlite`. Приложение читает файл без записи.

По умолчанию отрисовка работает на CPU через tiny-skia. Для проверки GPU используйте `cargo run --locked --features gpu -- --renderer=gpu`.

## Serial Monitor

[Отдельный графический монитор](docs/serial-monitor.md) открывает записи BIN, RAW, HEX, журналы DOM2000 и [диагностические ZIP](docs/diagnostic-format.md). Для проверки без оборудования выполните `cargo run --locked -p serial-monitor`. При запуске эмулятор обменивается пакетами с программой. Нажмите на пакет для паузы и выберите поле в расшифровке, чтобы подсветить его байты. В режиме записи монитор показывает данные с выделенного входа по мере поступления. В режиме анализа можно открыть сохранённый ZIP и проверить те же показания.

Для локальной сборки комплекта на Mac с Apple Silicon запустите `bash packaging/monitor-macos.sh`. В GitHub Actions процесс **Serial Monitor · Windows x86** собирает ZIP для проверки. При публикации релиза с тегом вида `serial-monitor-v0.1.0` он прикладывает к этому релизу `serial-monitor.exe` и `serial-monitor-windows-x86.zip`. Открытие PR и ручная проверка не создают релиз.

## Что входит в проект

| Каталог | Назначение |
|---|---|
| [src](src) и [ui-iced](crates/ui-iced) | Запуск, выбор источника, мнемосхема и экраны |
| [model](crates/model) и [telemetry](crates/telemetry) | Состояние, воспроизведение, расчёты и имитация отдельно от Iced |
| [archive](crates/archive) и [export](crates/export) | Чтение SQLite, расчёт выборок и экспорт |
| [collector](crates/collector) | Фоновые процессы `eles-collector` и `eles-emulator`, проверка кадров, запись SQLite |
| [serial-monitor](crates/serial-monitor) и [serial-diagnostics](crates/serial-diagnostics) | Графический анализатор, проверка записей, импорт и сохранение сеансов |
| [com-port-reader](crates/com-port-reader/README.md) | Утилита `com_port_reader` для приёма необработанных байтов на выделенном входе |
| [tools/archive](tools/archive/README.md) | Генерация данных, импорт копий DOM2000, независимая проверка ведомостей |
| [packaging](packaging) | Сборка для macOS и Windows x86, сценарии запуска и [одиночный BAT для журналов](packaging/collect-dom2000-logs.bat) |
| [Ветка experiments/ui-probes](https://github.com/karimUzden09/eshcockon-diagnostick-programms/tree/experiments/ui-probes) | Изолированные пробы интерфейсов Iced и GPUI |

Для Windows x86 с установленной целью Rust и MSVC выполните `cargo build --locked --release --workspace --bins --target i686-pc-windows-msvc`. Скопируйте обе демонстрационные базы рядом с `eshkakon.exe`. Сценарий `packaging/windows-x86.sh` предназначен для кросс-сборки на Mac с Zig и LLVM.

## Проверки

В чистом клоне тесты сами создают временные базы. Нужен интерпретатор Python 3.10+ с SQLite 3.37+ для интеграционных проверок. По умолчанию тесты Rust ищут `python` в Windows и `python3` в Unix. В переменной `PYTHON` можно задать путь к интерпретатору.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
python3 -m unittest discover -s tools/archive
```

Для отдельной сверки 167 ведомостей создайте демонстрационный месяц и запустите расчёт. В Windows для конвейера используйте `cmd.exe`.

```sh
python3 tools/archive/prepare_demo.py
cargo run --locked -p eshkakon-model --example audit | python3 tools/archive/check_reports.py
```

Для проверки фоновых процессов и виртуальных портов на macOS или Linux соберите отдельную стендовую версию. В обычной сборке активный опрос отключён.

```sh
cargo build --locked -p eshkakon-collector --bins -p com_port_reader \
  --features eshkakon-collector/bench-poll --target-dir target/bench
ELES_BIN_DIR="$PWD/target/bench/debug" READER_BIN="$PWD/target/bench/debug/com_port_reader" \
  python3 -m unittest discover -s tests -v
```

Одна дополнительная проверка калибровок требует локальных копий `A/DOM2000.pri` и `B/DOM2000.pri` в папке `DOM2000_FIXTURES`. Она исключена из обычного прогона. Для неё предусмотрен запуск `cargo test --locked -p eshkakon-collector --lib scales_match_supplied_object_two_pri_files -- --ignored`.

## Что проверяем дальше

[План следующих изменений](docs/roadmap.md) · [Проверки GitHub Actions](.github/workflows/ci.yml)

Эмулятор проверяет внутреннюю согласованность реализации. Обмен с физическим контроллером и коэффициенты конкретных профилей предстоит подтвердить. Используйте активный опрос только на изолированном стенде. Не открывайте порт, занятый работающей DOM2000.

1. [Проверить приём по имеющимся журналам](https://github.com/karimUzden09/eshcockon-diagnostick-programms/issues/1).
2. [Испытать BAT и приложение на Windows 10 x86](https://github.com/karimUzden09/eshcockon-diagnostick-programms/issues/2).
3. [Проверить калибровки и расчёты ведомостей](https://github.com/karimUzden09/eshcockon-diagnostick-programms/issues/3).

Материалы исследования остаются в локальной папке `research/`. Базы и результаты испытаний хранятся вне Git. Не прикладывайте к задачам и PR установочные файлы, рабочие журналы, конфигурацию и записи обмена. Для воспроизведения ошибок используйте искусственные данные.
