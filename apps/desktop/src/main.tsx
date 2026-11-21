import { invoke } from "@tauri-apps/api/core";
import { type FormEvent, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { MarketPanel } from "./market";
import "./style.css";

type Startup =
	| { status: "opening" | "offline" }
	| { status: "unavailable"; reason: string }
	| { status: "ready"; name: string };

async function openProfile(): Promise<Startup> {
	try {
		if ((await invoke<unknown>("trading_mode")) !== "paper") {
			return { status: "offline" };
		}
	} catch {
		return { status: "offline" };
	}
	try {
		const name = await invoke<string>("profile_name");
		return { status: "ready", name };
	} catch (error) {
		return {
			status: "unavailable",
			reason:
				typeof error === "string"
					? error
					: "Перезапустите приложение, чтобы открыть профиль.",
		};
	}
}

function ProfileForm({ initialName }: { initialName: string }) {
	const [name, setName] = useState(initialName);
	const [storedName, setStoredName] = useState(initialName);
	const [saving, setSaving] = useState(false);
	const [saved, setSaved] = useState(false);
	const [error, setError] = useState("");

	async function save(event: FormEvent<HTMLFormElement>) {
		event.preventDefault();
		if (saving || name === storedName) return;
		setSaving(true);
		setError("");
		setSaved(false);
		try {
			const persisted = await invoke<string>("save_profile_name", { name });
			setStoredName(persisted);
			setName(persisted);
			setSaved(true);
		} catch (reason) {
			setError(
				typeof reason === "string"
					? reason
					: "Не удалось сохранить имя. Повторите попытку.",
			);
		} finally {
			setSaving(false);
		}
	}

	return (
		<form onSubmit={save}>
			<label htmlFor="profile-name">Имя профиля</label>
			<div className="controls">
				<input
					id="profile-name"
					value={name}
					autoComplete="off"
					disabled={saving}
					aria-describedby="name-hint"
					onChange={(event) => {
						setName(event.currentTarget.value);
						setSaved(false);
						setError("");
					}}
				/>
				<button type="submit" disabled={saving || name === storedName}>
					{saving ? "Сохраняем…" : "Сохранить"}
				</button>
			</div>
			<p id="name-hint">От 1 до 40 символов.</p>
			<p className="feedback" role="status">
				{saved ? "Имя сохранено." : ""}
			</p>
			{error && <p role="alert">{error}</p>}
		</form>
	);
}

function App() {
	const [startup, setStartup] = useState<Startup>({ status: "opening" });
	useEffect(() => {
		void openProfile().then(setStartup);
	}, []);

	const displayMode = {
		opening: "Проверяем…",
		offline: "Режим недоступен",
		unavailable: "Paper",
		ready: "Paper",
	}[startup.status];

	return (
		<main>
			<header>
				<span className="mark" aria-hidden="true" />
				<h1>Funding Terminal</h1>
				<span className="version">v0.2.1</span>
			</header>
			<div className="workspace">
				<section aria-labelledby="mode-heading">
					<h2 id="mode-heading">Режим терминала</h2>
					<output>{displayMode}</output>
					<p>
						{startup.status === "offline"
							? "Не удалось получить режим из ядра приложения."
							: "Отправка ордеров отключена."}
					</p>
				</section>
				{startup.status === "ready" && (
					<ProfileForm initialName={startup.name} />
				)}
				{startup.status === "unavailable" && (
					<section aria-labelledby="error-heading">
						<h2 id="error-heading">Профиль недоступен</h2>
						<p role="alert">{startup.reason}</p>
					</section>
				)}
			</div>
			{(startup.status === "ready" || startup.status === "unavailable") && (
				<MarketPanel />
			)}
		</main>
	);
}

const root = document.getElementById("root");
if (root) {
	createRoot(root).render(<App />);
}
