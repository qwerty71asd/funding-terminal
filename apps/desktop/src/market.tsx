import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";

type RateRow = {
	coin: string;
	venue: string;
	hourlyPct: string;
	intervalHours: number;
	nextFundingMs: number;
	updatedMs: number;
	stale: boolean;
};

type Snapshot = {
	plan: string;
	delaySeconds: number;
	freshnessMs: number;
	stale: boolean;
	rejectedRows: number;
	rates: RateRow[];
	candidateCount: number;
};

const utc = new Intl.DateTimeFormat("ru-RU", {
	timeZone: "UTC",
	dateStyle: "short",
	timeStyle: "medium",
});
const venueNames = new Map([
	["bybit_futures", "Bybit"],
	["okx_futures", "OKX"],
]);

function RateTable({ snapshot }: { snapshot: Snapshot }) {
	return (
		<>
			<p className="snapshot-stamp">
				<strong>
					{snapshot.stale
						? "Снимок устарел"
						: "Снимок актуален с учётом задержки"}
				</strong>
				{" · "}
				{utc.format(snapshot.freshnessMs)} UTC
			</p>
			<p>
				Тариф {snapshot.plan} · Задержка источника {snapshot.delaySeconds} с
			</p>
			{snapshot.rejectedRows > 0 && (
				<p>Пропущено строк: {snapshot.rejectedRows}.</p>
			)}
			{snapshot.rates.length === 0 ? (
				<p>В снимке нет ставок для отображения.</p>
			) : (
				<div className="table-scroll">
					<table>
						<caption>Ставки источника · время в UTC</caption>
						<thead>
							<tr>
								<th scope="col">Монета</th>
								<th scope="col">Площадка</th>
								<th scope="col">Ставка, %/ч</th>
								<th scope="col">Интервал, ч</th>
								<th scope="col">Ближайшая выплата</th>
								<th scope="col">Обновлено</th>
							</tr>
						</thead>
						<tbody>
							{snapshot.rates.map((row) => (
								<tr key={JSON.stringify([row.coin, row.venue])}>
									<th scope="row">{row.coin}</th>
									<td>{venueNames.get(row.venue) ?? row.venue}</td>
									<td className="numeric">{row.hourlyPct.replace(".", ",")}</td>
									<td className="numeric">{row.intervalHours}</td>
									<td>{utc.format(row.nextFundingMs)}</td>
									<td>
										{utc.format(row.updatedMs)}
										{row.stale && (
											<strong className="row-warning">Устарела</strong>
										)}
									</td>
								</tr>
							))}
						</tbody>
					</table>
				</div>
			)}
		</>
	);
}

function KeyInstructions() {
	return (
		<details>
			<summary>Как настроить ключ</summary>
			<ol>
				<li>
					Откройте «Диспетчер учётных данных» в меню «Пуск» и выберите «Учётные
					данные Windows».
				</li>
				<li>
					Добавьте общие учётные данные. В поле адреса укажите{" "}
					<code>FundingTerminal/HookScreener</code>, в имени пользователя —
					HookScreener, в пароле — свой ключ API HookScreener.
				</li>
				<li>Сохраните запись и нажмите «Проверить ключ» в терминале.</li>
			</ol>
		</details>
	);
}

export function MarketPanel() {
	const [configured, setConfigured] = useState<boolean | null>(null);
	const [busy, setBusy] = useState<"check" | "refresh" | null>("check");
	const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
	const [checkError, setCheckError] = useState("");
	const [refreshError, setRefreshError] = useState("");
	const [clockError, setClockError] = useState(false);
	const hasSnapshot = snapshot !== null;

	useEffect(() => {
		let active = true;
		Promise.allSettled([
			invoke<boolean>("hookscreener_key_configured"),
			invoke<Snapshot | null>("funding_snapshot"),
		]).then(([key, saved]) => {
			if (!active) return;
			if (key.status === "fulfilled") setConfigured(key.value);
			else
				setCheckError(
					typeof key.reason === "string"
						? key.reason
						: "Не удалось проверить хранилище учётных данных.",
				);
			if (saved.status === "fulfilled") setSnapshot(saved.value);
			else setClockError(true);
			setBusy(null);
		});
		return () => {
			active = false;
		};
	}, []);

	useEffect(() => {
		if (!hasSnapshot || busy) return;
		let active = true;
		const timer = window.setInterval(async () => {
			try {
				const saved = await invoke<Snapshot | null>("funding_snapshot");
				if (active && saved) {
					setSnapshot(saved);
					setClockError(false);
				}
			} catch {
				if (active) setClockError(true);
			}
		}, 30_000);
		return () => {
			active = false;
			window.clearInterval(timer);
		};
	}, [hasSnapshot, busy]);

	async function checkKey() {
		setBusy("check");
		setCheckError("");
		try {
			setConfigured(await invoke<boolean>("hookscreener_key_configured"));
		} catch (reason) {
			setConfigured(null);
			setCheckError(
				typeof reason === "string"
					? reason
					: "Не удалось проверить хранилище учётных данных.",
			);
		} finally {
			setBusy(null);
		}
	}

	async function refresh() {
		setBusy("refresh");
		try {
			const next = await invoke<Snapshot>("refresh_funding");
			setSnapshot(next);
			setRefreshError("");
			setClockError(false);
		} catch (reason) {
			setRefreshError(
				typeof reason === "string" ? reason : "Источник не ответил.",
			);
			try {
				setConfigured(await invoke<boolean>("hookscreener_key_configured"));
			} catch {
				setConfigured(null);
			}
		} finally {
			setBusy(null);
		}
	}

	return (
		<>
			<section className="market" aria-labelledby="rates-title">
				<div className="market-header">
					<div>
						<h2 id="rates-title">Ставки HookScreener</h2>
						<p>
							{configured === true
								? "Ключ настроен"
								: configured === false
									? "Ключ не настроен"
									: busy === "check"
										? "Проверяем ключ…"
										: "Состояние ключа неизвестно"}
						</p>
					</div>
					{configured ? (
						<button type="button" disabled={busy !== null} onClick={refresh}>
							{busy === "refresh" ? "Получаем ставки…" : "Обновить ставки"}
						</button>
					) : (
						<button type="button" disabled={busy !== null} onClick={checkKey}>
							Проверить ключ
						</button>
					)}
				</div>
				{configured !== true && <KeyInstructions />}
				{checkError && <p role="alert">{checkError}</p>}
				{refreshError && (
					<p role="alert">
						Не удалось обновить ставки. {refreshError}{" "}
						{snapshot && "Показан предыдущий снимок."}
					</p>
				)}
				{clockError && (
					<p role="alert">Не удалось перепроверить свежесть данных.</p>
				)}
				{snapshot && <RateTable snapshot={snapshot} />}
				{configured && !snapshot && !refreshError && (
					<p>Нажмите «Обновить ставки», чтобы получить снимок.</p>
				)}
			</section>
			<section className="opportunities" aria-labelledby="opportunities-title">
				<h2 id="opportunities-title">
					Мои связки · {snapshot?.candidateCount ?? 0}
				</h2>
				<p>Нет добавленных бирж. Подключение аккаунтов появится в v0.3.</p>
			</section>
		</>
	);
}
