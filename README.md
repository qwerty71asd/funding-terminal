# Funding Terminal

Windows-терминал для сравнения ставок funding и учебного расчёта двух встречных позиций. В v0.5.1 можно подключить по одному учебному аккаунту Bybit и OKX, просмотреть ставки HookScreener и оценить размеры позиций, маржу, выплаты и комиссии. Учебный расчёт в Paper открывается без ключей.

**Демо без ключей.** Соберите приложение по инструкции ниже. В разделе **Мои связки** нажмите **Учебный пример 100 USDT**. Калькулятор покажет объёмы двух позиций, требуемую маржу, комиссии и ожидаемые выплаты. Режим Paper выполняет расчёт без отправки ордеров. [Пошаговый пример v0.5.1](docs/releases/v0.5.1/README.md#учебный-расчёт-за-несколько-минут)

![Окно Funding Terminal v0.5.1 с тестовыми данными](docs/releases/v0.5.1/window.png)

Расчёт находится в Rust-ядре и тестируется отдельно от окна Tauri и React. Он учитывает, что Bybit задаёт объём в единицах базового актива, а OKX — в контрактах. [Код калькулятора](crates/funding-core/src/calculator.rs) · [Тесты расчёта](crates/funding-core/tests/trade_calculator.rs) · [Аудит v0.5.1](docs/audits/v0.5.1.md)

В v0.6 запланирован собственный скринер на публичных данных Bybit и OKX со сравнением охвата монет с HookScreener. [План v0.6](docs/ROADMAP.md#v06--свой-скринер)

[Руководство пользователя](docs/USER_GUIDE.md) · [Версии и пошаговая приёмка](docs/CUSTOMER_ROADMAP.md) · [План разработки](docs/ROADMAP.md) · [Проверки и состояние сборки](docs/PROJECT_STATUS.md) · [История изменений](CHANGELOG.md)

## Запуск на Windows

Для разработки нужны Rust stable с MSVC, компоненты C++ Build Tools и Windows SDK, WebView2 Runtime, Node.js и npm. Версии сборочного окружения указаны в [статусе](docs/PROJECT_STATUS.md). [Требования Tauri 2 для Windows](https://v2.tauri.app/start/prerequisites/#windows)

В PowerShell из корня проекта запускается режим разработки с локальным Vite и окном Tauri.

```powershell
Set-Location apps/desktop
npm.cmd ci
npm.cmd run tauri -- dev
```

Чтобы получить Windows EXE с встроенным интерфейсом, из того же каталога выполните следующую команду. При первом получении зависимостей Cargo и npm нужен доступ к их реестрам.

```powershell
npm.cmd run tauri -- build --no-bundle -- --locked
```

Путь к проверенной сборке указан в [отчёте версии](docs/PROJECT_STATUS.md). При обычной локальной сборке готовый файл — `apps/desktop/src-tauri/target/release/funding-terminal-desktop.exe` относительно корня. Для запуска на машине с WebView2 Runtime установка инструментов разработки не требуется.

## Проверка изменений

Ядро проверяется отдельно от desktop-зависимостей. Команды запускаются из корня.

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --all-targets --locked
cargo build --workspace --all-targets --locked
```

Для рабочей копии с установленными npm-зависимостями проверяются также frontend и отдельный Cargo workspace оболочки.

```powershell
Set-Location apps/desktop
npm.cmd run check
npm.cmd run build
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --features custom-protocol --locked -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --all-targets --features custom-protocol --locked
```

## Навигация

- За слоями и источниками данных — [архитектура](docs/ARCHITECTURE.md), [термины](GLOSSARY.md) и [контракты API](docs/API_CONTRACTS.md).
- За проверками и рисками — [план тестирования](docs/TEST_PLAN.md) и [безопасность](docs/SECURITY.md).
- За правилами разработки, основаниями и нерешёнными вопросами — [AGENTS.md](AGENTS.md), [журнал решений](docs/DECISIONS.md) и [открытые вопросы](docs/OPEN_QUESTIONS.md).
