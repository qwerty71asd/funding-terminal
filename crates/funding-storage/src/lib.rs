#![forbid(unsafe_code)]

mod database;

use std::{error::Error, fmt, path::PathBuf};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Profile {
    pub name: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileError {
    InvalidName,
    Open,
    InvalidSchema,
    NewerSchema,
    Read,
    Write,
    Stopped,
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidName => "Введите имя от 1 до 40 символов без управляющих знаков.",
            Self::Open => {
                "Не удалось открыть локальное хранилище. Проверьте доступ к папке приложения."
            }
            Self::InvalidSchema => "Не удалось прочитать формат локального хранилища.",
            Self::NewerSchema => {
                "Эта версия терминала не поддерживает версию локального хранилища."
            }
            Self::Read => "Не удалось прочитать сохранённый профиль.",
            Self::Write => "Не удалось сохранить имя. Проверьте доступ к папке и свободное место.",
            Self::Stopped => "Работа с профилем остановлена. Откройте приложение снова.",
        })
    }
}

impl Error for ProfileError {}

type ProfileReply = oneshot::Sender<Result<Profile, ProfileError>>;

enum Command {
    Read(ProfileReply),
    Rename(String, ProfileReply),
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
            let connection = match database::open(&path) {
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
                    Command::Read(reply) => {
                        let _ = reply.send(database::read_profile(&connection));
                    }
                    Command::Rename(name, reply) => {
                        let _ = reply.send(database::rename(&connection, &name));
                    }
                }
            }
        });
        ready.await.map_err(|_| ProfileError::Stopped)??;
        Ok(Self { commands, worker })
    }

    pub async fn profile(&self) -> Result<Profile, ProfileError> {
        self.request(Command::Read).await
    }

    pub async fn set_profile_name(&self, name: String) -> Result<Profile, ProfileError> {
        let normalized = validated_name(&name)?.to_owned();
        self.request(|reply| Command::Rename(normalized, reply))
            .await
    }

    async fn request(
        &self,
        command: impl FnOnce(ProfileReply) -> Command,
    ) -> Result<Profile, ProfileError> {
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

fn validated_name(input: &str) -> Result<&str, ProfileError> {
    let name = input.trim();
    if name.is_empty() || name.chars().count() > 40 || input.chars().any(char::is_control) {
        return Err(ProfileError::InvalidName);
    }
    Ok(name)
}
