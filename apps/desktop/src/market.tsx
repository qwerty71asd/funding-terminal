import { invoke } from "@tauri-apps/api/core";
import { type FormEvent, useEffect, useRef, useState } from "react";

type SnapshotStaleReason = "tooOld" | "futureTimestamp";
type RateStaleReason = SnapshotStaleReason | "snapshotStale" | "fundingPassed";

type RateRow = {
	coin: string;
	venue: string;
	hourlyPct: string;
	intervalHours: number;
	nextFundingMs: number;
	updatedMs: number;
	staleReason: RateStaleReason | null;
};

type Snapshot = {
	plan: string;
	delaySeconds: number;
	freshnessMs: number;
	checkedAtMs: number;
	staleReason: SnapshotStaleReason | null;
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

const snapshotWarnings: Record<SnapshotStaleReason, string> = {
	tooOld: "Снимок старше порога",
	futureTimestamp: "Время снимка позже проверки",
};
const rowWarnings: Record<RateStaleReason, string> = {
	tooOld: "Строка старше порога",
	futureTimestamp: "Время строки позже проверки",
	snapshotStale: "Снимок устарел",
	fundingPassed: "Время ближайшей выплаты уже прошло",
};

function formatDuration(seconds: number) {
	return `${Math.floor(seconds / 60)} мин ${seconds % 60} с`;
}

function formatAge(checkedAtMs: number, timestampMs: number) {
	const ageMs = checkedAtMs - timestampMs;
	const duration = formatDuration(Math.ceil(Math.abs(ageMs) / 1000));
	return ageMs < 0 ? `На ${duration} позже проверки` : `Возраст: ${duration}`;
}

function RateTable({ snapshot }: { snapshot: Snapshot }) {
	return (
		<>
			<p className="snapshot-stamp">
				<strong>
					{snapshot.staleReason
						? "Снимок устарел"
						: "Снимок актуален с учётом задержки"}
				</strong>
				{" · "}
				{utc.format(snapshot.freshnessMs)} UTC ·{" "}
				{formatAge(snapshot.checkedAtMs, snapshot.freshnessMs)}
				{snapshot.staleReason && (
					<span className="row-warning">
						{snapshotWarnings[snapshot.staleReason]}
					</span>
				)}
			</p>
			<p>
				Тариф {snapshot.plan}. Задержка источника:{" "}
				{formatDuration(snapshot.delaySeconds)}. Порог предупреждения:{" "}
				{formatDuration(snapshot.delaySeconds + 60)}.
			</p>
			<p>
				Если у ставки есть предупреждение, перепроверьте её на бирже перед
				расчётом.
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
										<span className="rate-age">
											{formatAge(snapshot.checkedAtMs, row.updatedMs)}
										</span>
										{row.staleReason && (
											<strong className="row-warning">
												{rowWarnings[row.staleReason]}
											</strong>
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

export function MarketPanel() {
	const [configured, setConfigured] = useState<boolean | null>(null);
	const [busy, setBusy] = useState<"check" | "refresh" | "save" | null>(
		"check",
	);
	const [editingKey, setEditingKey] = useState(false);
	const [keySaved, setKeySaved] = useState(false);
	const [saveError, setSaveError] = useState(false);
	const keyInput = useRef<HTMLInputElement>(null);
	const keyTrigger = useRef<HTMLButtonElement>(null);
	const restoreKeyFocus = useRef(false);
	const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
	const [checkError, setCheckError] = useState("");
	const [refreshError, setRefreshError] = useState("");
	const [clockError, setClockError] = useState(false);
	const hasSnapshot = snapshot !== null;

	useEffect(() => {
		if (editingKey) keyInput.current?.focus();
		else if (restoreKeyFocus.current) {
			keyTrigger.current?.focus();
			restoreKeyFocus.current = false;
		}
	}, [editingKey]);

	function closeKeyForm() {
		if (keyInput.current) keyInput.current.value = "";
		restoreKeyFocus.current = true;
		setEditingKey(false);
		setSaveError(false);
	}

	async function saveKey(event: FormEvent<HTMLFormElement>) {
		event.preventDefault();
		const input = keyInput.current;
		if (!input?.value || busy) return;
		setBusy("save");
		setSaveError(false);
		try {
			const write = invoke<void>("save_hookscreener_key", { key: input.value });
			input.value = "";
			await write;
			setConfigured(true);
			setCheckError("");
			setKeySaved(true);
			closeKeyForm();
		} catch {
			input.value = "";
			setSaveError(true);
			input.focus();
		} finally {
			setBusy(null);
		}
	}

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
					<div className="controls">
						{!editingKey && (
							<button
								type="button"
								ref={keyTrigger}
								disabled={busy !== null}
								onClick={() => {
									setKeySaved(false);
									setEditingKey(true);
								}}
							>
								{configured ? "Заменить ключ" : "Добавить ключ"}
							</button>
						)}
						{configured ? (
							<button
								type="button"
								disabled={editingKey || busy !== null}
								onClick={refresh}
							>
								{busy === "refresh" ? "Получаем ставки…" : "Обновить ставки"}
							</button>
						) : (
							<button
								type="button"
								disabled={editingKey || busy !== null}
								onClick={checkKey}
							>
								Проверить ключ
							</button>
						)}
					</div>
				</div>
				{editingKey && (
					<form autoComplete="off" onSubmit={saveKey}>
						<label htmlFor="hookscreener-key">Ключ API HookScreener</label>
						<div className="controls">
							<input
								id="hookscreener-key"
								ref={keyInput}
								type="password"
								autoComplete="off"
								spellCheck={false}
								autoCapitalize="none"
								readOnly={busy === "save"}
								required
								aria-describedby="key-storage"
							/>
							<button type="submit" disabled={busy !== null}>
								{busy === "save" ? "Сохраняем…" : "Сохранить ключ"}
							</button>
							<button
								type="button"
								disabled={busy !== null}
								onClick={closeKeyForm}
							>
								Отмена
							</button>
						</div>
						<p id="key-storage">
							Ключ сохраняется в защищённом хранилище текущего пользователя
							Windows.
						</p>
						{saveError && (
							<p role="alert">
								Не удалось сохранить ключ. Проверьте значение и повторите
								попытку.
							</p>
						)}
					</form>
				)}
				{keySaved && (
					<p className="feedback" role="status">
						Ключ сохранён.
					</p>
				)}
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
