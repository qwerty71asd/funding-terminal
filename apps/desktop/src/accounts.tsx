import { invoke } from "@tauri-apps/api/core";
import { type FormEvent, useEffect, useRef, useState } from "react";

const venues = ["bybit", "okx"] as const;
type Venue = (typeof venues)[number];
type Environment = "demo" | "testnet";
type CheckStatus =
	| "connected"
	| "restricted"
	| "rejected"
	| "wrongEnvironment"
	| "ipRestricted"
	| "clock"
	| "rateLimited"
	| "unavailable"
	| "invalidResponse";

export type AccountView = {
	venue: Venue;
	environment: Environment;
	credentialStatus: "missing" | "configured" | "unavailable";
	checkStatus: CheckStatus | null;
	checkedAtMs: number | null;
};

const exchangeLabels: Record<Venue, string> = { bybit: "Bybit", okx: "OKX" };
const environmentLabels: Record<Environment, string> = {
	demo: "Demo",
	testnet: "Testnet",
};
const credentialLabels: Record<AccountView["credentialStatus"], string> = {
	missing: "Ключ не привязан",
	configured: "Ключ привязан",
	unavailable: "Хранилище Windows недоступно",
};
const checkLabels: Record<CheckStatus, string> = {
	connected: "Чтение аккаунта подтверждено",
	restricted: "Проверка выявила ограничение прав или режима счёта",
	rejected:
		"Биржа отклонила ключ или подпись. Возможно, ключ отозван или принадлежит другой среде.",
	wrongEnvironment: "Ключ не соответствует среде аккаунта",
	ipRestricted: "Биржа ограничила доступ с этого IP-адреса",
	clock: "Время запроса отклонено. Проверьте часы Windows.",
	rateLimited: "Биржа ограничила частоту запросов. Повторите позже.",
	unavailable: "Биржа недоступна. Повторите проверку.",
	invalidResponse: "Биржа вернула неожиданный ответ",
};

const operationCopy = {
	create_exchange_account: {
		error: "Не удалось добавить аккаунт.",
		success: "Аккаунт добавлен.",
	},
	reconfigure_exchange_account: {
		error: "Не удалось сменить среду аккаунта.",
		success: "Среда аккаунта сохранена.",
	},
	save_exchange_credentials: {
		error:
			"Не удалось сохранить ключ и подтвердить запись. Проверьте поля и доступность хранилища Windows.",
		success: "Ключ записан и успешно прочитан из хранилища Windows.",
	},
	verify_exchange_credentials: {
		error: "Не удалось прочитать ключ из хранилища Windows.",
		success: "Ключ успешно прочитан из хранилища Windows.",
	},
	check_exchange_account: {
		error: "Не удалось завершить проверку подключения.",
		success: "",
	},
	disconnect_exchange_account: {
		error: "Не удалось отключить ключ аккаунта.",
		success: "Ключ аккаунта отключён.",
	},
};
type AccountCommand = keyof typeof operationCopy;
type AccountArgs = Record<string, string | null>;
type AccountForm = "environment" | "key" | "disconnect";

const utc = new Intl.DateTimeFormat("ru-RU", {
	timeZone: "UTC",
	dateStyle: "short",
	timeStyle: "medium",
});

function EnvironmentForm({
	account,
	busy,
	onSave,
	onCancel,
}: {
	account?: AccountView;
	busy: boolean;
	onSave: (environment: Environment) => void;
	onCancel: () => void;
}) {
	const [environment, setEnvironment] = useState<Environment>(
		account?.environment ?? "demo",
	);
	const environmentInput = useRef<HTMLSelectElement>(null);
	const unchanged = account?.environment === environment;

	useEffect(() => environmentInput.current?.focus(), []);

	function save(event: FormEvent<HTMLFormElement>) {
		event.preventDefault();
		if (!busy && !unchanged) onSave(environment);
	}

	return (
		<form className="account-form" onSubmit={save}>
			<label>
				Среда аккаунта
				<select
					ref={environmentInput}
					value={environment}
					disabled={busy}
					onChange={(event) =>
						setEnvironment(event.currentTarget.value as Environment)
					}
				>
					<option value="demo">Demo</option>
					<option value="testnet">Testnet</option>
				</select>
			</label>
			<div className="controls">
				<button type="submit" disabled={busy || unchanged}>
					{busy
						? "Сохраняем…"
						: account
							? "Сохранить среду"
							: "Сохранить аккаунт"}
				</button>
				<button
					type="button"
					className="secondary"
					disabled={busy}
					onClick={onCancel}
				>
					Отмена
				</button>
			</div>
		</form>
	);
}

function CredentialsForm({
	account,
	busy,
	onSave,
	onCancel,
}: {
	account: AccountView;
	busy: boolean;
	onSave: (
		key: string,
		secret: string,
		passphrase: string | null,
	) => Promise<boolean>;
	onCancel: () => void;
}) {
	const keyInput = useRef<HTMLInputElement>(null);

	useEffect(() => keyInput.current?.focus(), []);

	async function save(event: FormEvent<HTMLFormElement>) {
		event.preventDefault();
		if (busy) return;
		const form = event.currentTarget;
		const data = new FormData(form);
		const key = data.get("key");
		const secret = data.get("secret");
		const passphrase = data.get("passphrase");
		if (
			typeof key !== "string" ||
			!key ||
			typeof secret !== "string" ||
			!secret
		)
			return;
		if (
			account.venue === "okx" &&
			(typeof passphrase !== "string" || !passphrase)
		)
			return;
		const saved = onSave(
			key,
			secret,
			typeof passphrase === "string" ? passphrase : null,
		);
		form.reset();
		if (!(await saved)) keyInput.current?.focus();
	}

	return (
		<form className="account-form" autoComplete="off" onSubmit={save}>
			<div className="account-fields">
				<label>
					API-ключ
					<input
						ref={keyInput}
						name="key"
						type="password"
						autoComplete="off"
						spellCheck={false}
						autoCapitalize="none"
						readOnly={busy}
						required
					/>
				</label>
				<label>
					Секрет API
					<input
						name="secret"
						type="password"
						autoComplete="off"
						spellCheck={false}
						autoCapitalize="none"
						readOnly={busy}
						required
					/>
				</label>
				{account.venue === "okx" && (
					<label>
						Парольная фраза API
						<input
							name="passphrase"
							type="password"
							autoComplete="off"
							spellCheck={false}
							autoCapitalize="none"
							readOnly={busy}
							required
						/>
					</label>
				)}
			</div>
			<p className="account-hint">
				Используйте ключ {environmentLabels[account.environment]} с правом
				чтения.
			</p>
			<div className="controls">
				<button type="submit" disabled={busy}>
					{busy ? "Сохраняем…" : "Сохранить ключ аккаунта"}
				</button>
				<button
					type="button"
					className="secondary"
					disabled={busy}
					onClick={onCancel}
				>
					Отмена
				</button>
			</div>
		</form>
	);
}

function AccountCard({
	venue,
	account,
	busy,
	update,
	reload,
}: {
	venue: Venue;
	account?: AccountView;
	busy: boolean;
	update: (command: AccountCommand, args: AccountArgs) => Promise<void>;
	reload: () => Promise<void>;
}) {
	const [form, setForm] = useState<AccountForm | null>(null);
	const [error, setError] = useState("");
	const [feedback, setFeedback] = useState("");
	const [pending, setPending] = useState<AccountCommand | null>(null);
	const environmentButton = useRef<HTMLButtonElement>(null);
	const keyButton = useRef<HTMLButtonElement>(null);
	const disconnectButton = useRef<HTMLButtonElement>(null);
	const restoreFocus = useRef<AccountForm | null>(null);
	const configured = account?.credentialStatus === "configured";
	const label = exchangeLabels[venue];

	useEffect(() => {
		if (form || busy) return;
		switch (restoreFocus.current) {
			case "environment":
				(environmentButton.current ?? keyButton.current)?.focus();
				break;
			case "key":
				keyButton.current?.focus();
				break;
			case "disconnect":
				(disconnectButton.current ?? keyButton.current)?.focus();
				break;
		}
		restoreFocus.current = null;
	}, [form, busy]);

	function edit(nextForm: AccountForm) {
		restoreFocus.current = nextForm;
		setError("");
		setFeedback("");
		setForm(nextForm);
	}

	function cancel() {
		setError("");
		setForm(null);
	}

	async function run(command: AccountCommand, args: AccountArgs) {
		setError("");
		setFeedback("");
		setPending(command);
		try {
			await update(command, args);
			setForm(null);
			setFeedback(operationCopy[command].success);
			return true;
		} catch (reason) {
			const configurationCommand =
				command === "create_exchange_account" ||
				command === "reconfigure_exchange_account";
			setError(
				configurationCommand && typeof reason === "string"
					? reason
					: operationCopy[command].error,
			);
			return false;
		} finally {
			setPending(null);
		}
	}

	function addAccount() {
		if (venue === "bybit") {
			edit("environment");
			return;
		}
		restoreFocus.current = "environment";
		void run("create_exchange_account", { venue, environment: "demo" });
	}

	const checkStatus = account?.checkStatus;
	return (
		<section
			className="account-card"
			aria-labelledby={`${venue}-account-title`}
		>
			<div className="account-card-heading">
				<h3 id={`${venue}-account-title`}>{label}</h3>
				{(account || venue === "okx") && (
					<span className="account-environment">
						{environmentLabels[account?.environment ?? "demo"]}
					</span>
				)}
			</div>
			{!account && !form && (
				<>
					<p>Аккаунт не добавлен.</p>
					<div className="controls account-actions">
						<button
							ref={environmentButton}
							type="button"
							disabled={busy}
							onClick={addAccount}
						>
							{pending === "create_exchange_account"
								? "Добавляем…"
								: "Добавить аккаунт"}
						</button>
					</div>
				</>
			)}
			{account && (
				<>
					<dl className="account-state">
						<div>
							<dt>Хранение ключа</dt>
							<dd>{credentialLabels[account.credentialStatus]}</dd>
						</div>
						{configured && (
							<div>
								<dt>Подключение к бирже</dt>
								<dd aria-live="polite">
									{checkStatus
										? (checkLabels[checkStatus] ??
											"Результат проверки неизвестен")
										: "Чтение аккаунта через API не проверено"}
									{account.checkedAtMs !== null && (
										<span className="account-hint account-timestamp">
											{utc.format(account.checkedAtMs)} UTC
										</span>
									)}
								</dd>
							</div>
						)}
					</dl>
					{!form && (
						<>
							{configured && (
								<div className="controls account-actions">
									<button
										type="button"
										className="secondary"
										disabled={busy}
										onClick={() =>
											void run(
												"verify_exchange_credentials",
												accountRoute(account),
											)
										}
									>
										{pending === "verify_exchange_credentials"
											? "Читаем ключ…"
											: "Проверить хранение ключа"}
									</button>
									<button
										type="button"
										disabled={busy}
										onClick={() =>
											void run("check_exchange_account", accountRoute(account))
										}
									>
										{pending === "check_exchange_account"
											? "Проверяем подключение…"
											: "Проверить подключение"}
									</button>
								</div>
							)}
							<div className="controls account-actions">
								{(configured || account.credentialStatus === "missing") && (
									<button
										ref={keyButton}
										type="button"
										className={configured ? "secondary" : undefined}
										disabled={busy}
										onClick={() => edit("key")}
									>
										{configured ? "Заменить ключ аккаунта" : "Привязать ключ"}
									</button>
								)}
								{configured && (
									<button
										ref={disconnectButton}
										type="button"
										className="secondary"
										disabled={busy}
										onClick={() => edit("disconnect")}
									>
										Отключить ключ
									</button>
								)}
								{venue === "bybit" &&
									account.credentialStatus === "missing" && (
										<button
											ref={environmentButton}
											type="button"
											className="secondary"
											disabled={busy}
											onClick={() => edit("environment")}
										>
											Сменить среду
										</button>
									)}
								{account.credentialStatus === "unavailable" && (
									<button
										type="button"
										className="secondary"
										disabled={busy}
										onClick={() => void reload()}
									>
										Повторить чтение хранилища
									</button>
								)}
							</div>
						</>
					)}
				</>
			)}
			{form === "environment" && (
				<EnvironmentForm
					account={account}
					busy={busy}
					onSave={(environment) =>
						void run(
							account
								? "reconfigure_exchange_account"
								: "create_exchange_account",
							{
								venue,
								environment,
							},
						)
					}
					onCancel={cancel}
				/>
			)}
			{form === "key" && account && (
				<CredentialsForm
					key={account.environment}
					account={account}
					busy={busy}
					onSave={(key, secret, passphrase) =>
						run("save_exchange_credentials", {
							...accountRoute(account),
							key,
							secret,
							passphrase,
						})
					}
					onCancel={cancel}
				/>
			)}
			{form === "disconnect" && account && (
				<div className="account-form">
					<p>Удалить ключ {label} из хранилища Windows?</p>
					<div className="controls">
						<button
							type="button"
							disabled={busy}
							onClick={() =>
								void run("disconnect_exchange_account", accountRoute(account))
							}
						>
							{busy ? "Отключаем…" : "Подтвердить отключение"}
						</button>
						<button
							type="button"
							className="secondary"
							disabled={busy}
							onClick={cancel}
						>
							Отмена
						</button>
					</div>
				</div>
			)}
			{feedback && (
				<p className="feedback" role="status">
					{feedback}
				</p>
			)}
			{error && <p role="alert">{error}</p>}
		</section>
	);
}

function accountRoute(account: AccountView) {
	return { venue: account.venue, environment: account.environment };
}

function accountLoadError(reason: unknown) {
	return typeof reason === "string"
		? reason
		: "Не удалось загрузить биржевые аккаунты.";
}

export function AccountsPanel({
	onChange,
}: {
	onChange: (accounts: AccountView[]) => void;
}) {
	const [accounts, setAccounts] = useState<AccountView[] | null>(null);
	const [busy, setBusy] = useState(true);
	const [error, setError] = useState("");
	const pending = useRef(false);

	useEffect(() => {
		let active = true;
		invoke<AccountView[]>("exchange_accounts")
			.then((result) => {
				if (!active) return;
				setAccounts(result);
				onChange(result);
			})
			.catch((reason: unknown) => {
				if (active) setError(accountLoadError(reason));
			})
			.finally(() => {
				if (active) setBusy(false);
			});
		return () => {
			active = false;
		};
	}, [onChange]);

	async function apply(
		command: "exchange_accounts" | AccountCommand,
		args?: AccountArgs,
	) {
		if (pending.current)
			throw new Error("An account operation is already in progress");
		pending.current = true;
		setBusy(true);
		setError("");
		try {
			const current = await invoke<AccountView[]>(command, args);
			setAccounts(current);
			onChange(current);
		} catch (reason) {
			// A native operation can update account state before a credential step fails.
			if (command !== "exchange_accounts") {
				const current = await invoke<AccountView[]>("exchange_accounts").catch(
					() => null,
				);
				if (current) {
					setAccounts(current);
					onChange(current);
				}
			}
			throw reason;
		} finally {
			pending.current = false;
			setBusy(false);
		}
	}

	async function reload() {
		try {
			await apply("exchange_accounts");
		} catch (reason) {
			setError(accountLoadError(reason));
		}
	}

	return (
		<section className="accounts" aria-labelledby="accounts-title">
			<h2 id="accounts-title">Биржевые аккаунты</h2>
			{accounts ? (
				<div className="account-grid">
					{venues.map((venue) => (
						<AccountCard
							key={venue}
							venue={venue}
							account={accounts.find((account) => account.venue === venue)}
							busy={busy}
							update={apply}
							reload={reload}
						/>
					))}
				</div>
			) : busy ? (
				<p>Загружаем аккаунты…</p>
			) : (
				<button type="button" onClick={() => void reload()}>
					Повторить загрузку
				</button>
			)}
			{error && <p role="alert">{error}</p>}
		</section>
	);
}
