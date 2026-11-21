# Funding Terminal

Windows-терминал для межбиржевого funding arbitrage. В v0.2 можно настроить доступ к HookScreener и вручную обновлять справочные ставки. У каждого рынка указаны единицы, актуальность и время ближайшей выплаты. Приложение также открывается без ключа и сохраняет имя локального профиля Paper. Подключение биржевых аккаунтов запланировано на v0.3.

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
