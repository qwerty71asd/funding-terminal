import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import "./style.css";

function App() {
	const [mode, setMode] = useState<"pending" | "paper" | "unavailable">(
		"pending",
	);

	useEffect(() => {
		invoke<unknown>("trading_mode").then(
			(value) => setMode(value === "paper" ? "paper" : "unavailable"),
			() => setMode("unavailable"),
		);
	}, []);

	return (
		<main>
			<header>
				<span className="mark" aria-hidden="true" />
				<h1>Funding Terminal</h1>
			</header>
			<section aria-labelledby="mode-heading">
				<h2 id="mode-heading">Режим терминала</h2>
				<output>
					{mode === "paper"
						? "Paper"
						: mode === "pending"
							? "Проверяем…"
							: "Режим недоступен"}
				</output>
				<p>
					{mode === "unavailable"
						? "Не удалось получить режим из ядра приложения."
						: "Отправка ордеров отключена."}
				</p>
			</section>
		</main>
	);
}

const root = document.getElementById("root");
if (root) {
	createRoot(root).render(<App />);
}
