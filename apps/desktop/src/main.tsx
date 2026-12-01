import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { AccountsPanel, type AccountView } from "./accounts";
import { MarketPanel } from "./market";
import "./style.css";

type Startup = "opening" | "offline" | "ready";

function App() {
	const [startup, setStartup] = useState<Startup>("opening");
	const [linkedVenues, setLinkedVenues] = useState<
		AccountView["venue"][] | null
	>(null);
	useEffect(() => {
		invoke<unknown>("trading_mode").then(
			(mode) => setStartup(mode === "paper" ? "ready" : "offline"),
			() => setStartup("offline"),
		);
	}, []);

	const updateAccounts = useCallback((accounts: AccountView[]) => {
		setLinkedVenues(
			accounts
				.filter((account) => account.credentialStatus === "configured")
				.map((account) => account.venue),
		);
	}, []);

	const displayMode = {
		opening: "Проверяем…",
		offline: "Режим недоступен",
		ready: "Paper",
	}[startup];

	return (
		<main>
			<header>
				<span className="mark" aria-hidden="true" />
				<h1>Funding Terminal</h1>
				<output
					className="mode"
					aria-label="Режим терминала"
					title={startup === "ready" ? "Отправка ордеров отключена" : undefined}
				>
					{displayMode}
				</output>
				<span className="version">v0.5.1</span>
			</header>
			{startup === "offline" && (
				<p role="alert">Не удалось получить режим из ядра приложения.</p>
			)}
			{startup === "ready" && (
				<>
					<details id="exchange-settings" className="disclosure">
						<summary>
							<span>Биржевые аккаунты</span>
							{linkedVenues && (
								<span className="account-summary">
									Подключено {linkedVenues.length} из 2
								</span>
							)}
						</summary>
						<AccountsPanel onChange={updateAccounts} />
					</details>
					<MarketPanel linkedVenues={linkedVenues ?? []} />
				</>
			)}
		</main>
	);
}

const root = document.getElementById("root");
if (root) {
	createRoot(root).render(<App />);
}
