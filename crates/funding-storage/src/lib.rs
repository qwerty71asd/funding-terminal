#![forbid(unsafe_code)]

mod accounts;
mod database;

pub use accounts::{AccountCheck, AccountProfile};

use std::{error::Error, fmt, path::PathBuf};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileError {
    InvalidEnvironment,
    DuplicateAccount,
    AccountNotFound,
    AccountRead,
    AccountWrite,
    Open,
    InvalidSchema,
    NewerSchema,
    Stopped,
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidEnvironment => "Эта среда недоступна для выбранной биржи.",
            Self::DuplicateAccount => "Для этой биржи уже настроен аккаунт.",
            Self::AccountNotFound => "Биржевой аккаунт не найден.",
            Self::AccountRead => "Не удалось прочитать биржевые аккаунты.",
            Self::AccountWrite => "Не удалось сохранить состояние биржевого аккаунта.",
            Self::Open => {
                "Не удалось открыть локальное хранилище. Проверьте доступ к папке приложения."
            }
            Self::InvalidSchema => "Не удалось прочитать формат локального хранилища.",
            Self::NewerSchema => {
                "Эта версия терминала не поддерживает версию локального хранилища."
            }
            Self::Stopped => "Работа с аккаунтами остановлена. Откройте приложение снова.",
        })
    }
}

impl Error for ProfileError {}

type Reply<T> = oneshot::Sender<Result<T, ProfileError>>;

enum Command {
    Accounts(Reply<Vec<AccountProfile>>),
    CreateAccount(String, String, Reply<AccountProfile>),
    ReconfigureAccount(String, String, Reply<AccountProfile>),
    SaveAccountCheck(String, Option<AccountCheck>, Reply<()>),
}

/// One blocking worker owns the SQLite connection. Requests run in queue order.
#[derive(Debug)]
pub struct ProfileStore {
    commands: mpsc::Sender<Command>,
    worker: JoinHandle<()>,
}

impl ProfileStore {
    pub async fn open(path: PathBuf) -> Result<Self, ProfileError> {
        let (commands, mut queue) = mpsc::channel(16);
        let (started, ready) = oneshot::channel();
        let worker = tokio::task::spawn_blocking(move || {
            let mut connection = match database::open(&path) {
                Ok(connection) => connection,
                Err(error) => {
                    let _ = started.send(Err(error));
                    return;
                }
            };
            if started.send(Ok(())).is_err() {
                return;
            }
            while let Some(command) = queue.blocking_recv() {
                match command {
                    Command::Accounts(reply) => {
                        let _ = reply.send(accounts::list(&connection));
                    }
                    Command::CreateAccount(venue, environment, reply) => {
                        let _ = reply.send(accounts::create(&mut connection, &venue, &environment));
                    }
                    Command::ReconfigureAccount(venue, environment, reply) => {
                        let _ = reply.send(accounts::reconfigure(
                            &mut connection,
                            &venue,
                            &environment,
                        ));
                    }
                    Command::SaveAccountCheck(venue, check, reply) => {
                        let _ =
                            reply.send(accounts::save_check(&connection, &venue, check.as_ref()));
                    }
                }
            }
        });
        ready.await.map_err(|_| ProfileError::Stopped)??;
        Ok(Self { commands, worker })
    }

    pub async fn accounts(&self) -> Result<Vec<AccountProfile>, ProfileError> {
        self.request(Command::Accounts).await
    }

    pub async fn create_account(
        &self,
        venue: String,
        environment: String,
    ) -> Result<AccountProfile, ProfileError> {
        self.request(|reply| Command::CreateAccount(venue, environment, reply))
            .await
    }

    pub async fn reconfigure_account(
        &self,
        venue: String,
        environment: String,
    ) -> Result<AccountProfile, ProfileError> {
        self.request(|reply| Command::ReconfigureAccount(venue, environment, reply))
            .await
    }

    pub async fn set_account_check(
        &self,
        venue: String,
        check: Option<AccountCheck>,
    ) -> Result<(), ProfileError> {
        self.request(|reply| Command::SaveAccountCheck(venue, check, reply))
            .await
    }

    async fn request<T>(
        &self,
        command: impl FnOnce(Reply<T>) -> Command,
    ) -> Result<T, ProfileError> {
        let (reply, response) = oneshot::channel();
        self.commands
            .send(command(reply))
            .await
            .map_err(|_| ProfileError::Stopped)?;
        response.await.map_err(|_| ProfileError::Stopped)?
    }

    /// Drain accepted commands and wait until the database file has been closed.
    pub async fn shutdown(self) -> Result<(), ProfileError> {
        drop(self.commands);
        self.worker.await.map_err(|_| ProfileError::Stopped)
    }
}
