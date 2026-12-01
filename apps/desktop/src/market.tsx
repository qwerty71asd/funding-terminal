import { invoke } from "@tauri-apps/api/core";
import { type FormEvent, useEffect, useMemo, useRef, useState } from "react";
import { type CalculatorCandidate, TradeCalculator } from "./calculator";
import { emptyFilters, FilterControls, prepareFilters } from "./filters";
import { type RateSnapshot, RateTable, utc, venueName } from "./rates";

type Candidate = CalculatorCandidate & {
	coin: string;
	longHourlyPct: string;
	shortHourlyPct: string;
	longFundingMs: number;
	shortFundingMs: number;
	spreadHourlyPct: string;
	stale: boolean;
};

type Snapshot = RateSnapshot & {
	catalogReady: boolean;
	catalogIncomplete: boolean;
	candidates: Candidate[];
};

function candidateKey(candidate: Candidate) {
	return JSON.stringify([
		candidate.coin,
		candidate.longVenue,
		candidate.longInstrument,
		candidate.shortVenue,
		candidate.shortInstrument,
	]);
}

function CandidateTable({
	candidates,
	selected,
	onSelect,
}: {
	candidates: Candidate[];
	selected: string | null;
	onSelect: (candidate: Candidate, trigger: HTMLButtonElement) => void;
}) {
	return (
		<div className="table-scroll">
			<table className="candidate-table">
				<caption>Время выплат в UTC</caption>
				<thead>
					<tr>
						<th scope="col">Монета</th>
						<th scope="col">Long</th>
						<th scope="col">Short</th>
						<th scope="col">
							Разница за час
							<span className="rate-column-unit">процентные пункты</span>
						</th>
						<th scope="col">Расчёт Paper</th>
					</tr>
				</thead>
				<tbody>
					{candidates.map((candidate) => (
						<tr key={candidateKey(candidate)}>
							<th scope="row">
								{candidate.coin}
								{candidate.stale && (
									<span className="row-warning">Данные устарели</span>
								)}
							</th>
							<td>
								{venueName(candidate.longVenue)} {candidate.longInstrument}
								<span className="rate-age">
									{utc.format(candidate.longFundingMs)}
								</span>
							</td>
							<td>
								{venueName(candidate.shortVenue)} {candidate.shortInstrument}
								<span className="rate-age">
									{utc.format(candidate.shortFundingMs)}
								</span>
							</td>
							<td className="numeric">
								{candidate.spreadHourlyPct.replace(".", ",")}
							</td>
							<td>
								<button
									type="button"
									className="secondary candidate-action"
									aria-label={`Рассчитать ${candidate.coin} · ${venueName(candidate.longVenue)} Long, ${venueName(candidate.shortVenue)} Short`}
									aria-expanded={selected === candidateKey(candidate)}
									aria-controls={
										selected === candidateKey(candidate)
											? "trade-calculator"
											: undefined
									}
									onClick={(event) => onSelect(candidate, event.currentTarget)}
								>
									Рассчитать
								</button>
							</td>
						</tr>
					))}
				</tbody>
			</table>
		</div>
	);
}

export function MarketPanel({
	linkedVenues,
}: {
	linkedVenues: readonly string[];
}) {
	const linkedVenueCount = linkedVenues.length;
	const [filters, setFilters] = useState(emptyFilters);
	const { query, error: filterError } = useMemo(
		() => prepareFilters(filters, linkedVenues),
		[filters, linkedVenues],
	);
	const [configured, setConfigured] = useState<boolean | null>(null);
	const [busy, setBusy] = useState<
		"check" | "refresh" | "save" | "catalog" | null
	>("check");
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
	const [catalogError, setCatalogError] = useState("");
	const projectedVenueCount = useRef(0);
	const calculatorTrigger = useRef<HTMLButtonElement>(null);
	const [calculator, setCalculator] = useState<{
		candidate: Candidate | null;
		opening: number;
	} | null>(null);
	const openingCount = useRef(0);
	const hasSnapshot = snapshot !== null;
	const allCandidates =
		linkedVenueCount === 2 ? (snapshot?.candidates ?? []) : [];
	const candidates = query
		? allCandidates.filter(
				(candidate) =>
					query.matchesCoin(candidate.coin) &&
					query.matchesRate(
						candidate.longVenue,
						candidate.longHourlyPct,
						candidate.longFundingMs,
					) &&
					query.matchesRate(
						candidate.shortVenue,
						candidate.shortHourlyPct,
						candidate.shortFundingMs,
					),
			)
		: [];

	function openCalculator(
		candidate: Candidate | null,
		trigger: HTMLButtonElement,
	) {
		calculatorTrigger.current = trigger;
		openingCount.current += 1;
		setCalculator({ candidate, opening: openingCount.current });
	}

	function closeCalculator() {
		setCalculator(null);
		calculatorTrigger.current?.focus();
	}

	useEffect(() => {
		if (linkedVenueCount < 2) {
			setCalculator((current) => (current?.candidate ? null : current));
		}
	}, [linkedVenueCount]);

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
		if (busy) return;
		let active = true;
		async function readSnapshot() {
			try {
				const saved = await invoke<Snapshot | null>("funding_snapshot");
				if (active) {
					projectedVenueCount.current = linkedVenueCount;
					setSnapshot(saved);
					setClockError(false);
				}
			} catch {
				if (active) setClockError(true);
			}
		}
		if (projectedVenueCount.current !== linkedVenueCount) void readSnapshot();
		const timer = hasSnapshot
			? window.setInterval(readSnapshot, 30_000)
			: undefined;
		return () => {
			active = false;
			if (timer !== undefined) window.clearInterval(timer);
		};
	}, [hasSnapshot, busy, linkedVenueCount]);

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

	async function refreshCatalog() {
		setBusy("catalog");
		setCatalogError("");
		try {
			setSnapshot(await invoke<Snapshot | null>("refresh_exchange_catalog"));
			setClockError(false);
		} catch (reason) {
			setCatalogError(
				typeof reason === "string" ? reason : "Биржи не ответили.",
			);
		} finally {
			setBusy(null);
		}
	}

	return (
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
							className="secondary"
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
							Не удалось сохранить ключ. Проверьте значение и повторите попытку.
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
			<FilterControls
				values={filters}
				onChange={setFilters}
				error={filterError}
			/>
			<section className="opportunities" aria-labelledby="opportunities-title">
				<div className="section-heading">
					<h2 id="opportunities-title">Мои связки · {candidates.length}</h2>
					<div className="controls">
						{linkedVenueCount === 2 && hasSnapshot && (
							<button
								type="button"
								className="secondary"
								disabled={editingKey || busy !== null}
								onClick={refreshCatalog}
							>
								{busy === "catalog"
									? "Получаем инструменты…"
									: "Обновить инструменты"}
							</button>
						)}
						<button
							type="button"
							className="secondary"
							aria-expanded={calculator?.candidate === null}
							aria-controls={
								calculator?.candidate === null ? "trade-calculator" : undefined
							}
							onClick={(event) => openCalculator(null, event.currentTarget)}
						>
							Учебный пример 100 USDT
						</button>
					</div>
				</div>
				{linkedVenueCount < 2 ? (
					<p>
						Для знакомства откройте учебный пример без ключей. Для поиска связок
						привяжите ключи Bybit и OKX в разделе «Биржевые аккаунты».
					</p>
				) : !snapshot ? (
					<p>Сначала получите снимок ставок HookScreener.</p>
				) : !snapshot.catalogReady ? (
					<p>
						Обновите инструменты Bybit и OKX для сопоставления ставок BTC и ETH.
					</p>
				) : !query ? null : allCandidates.length === 0 ? (
					<p>
						В этом снимке нет связок BTC и ETH с сопоставимыми контрактами USDT.
					</p>
				) : candidates.length === 0 ? (
					<p role="status">В снимке нет связок по выбранным фильтрам.</p>
				) : (
					<>
						<CandidateTable
							candidates={candidates}
							selected={
								calculator?.candidate
									? candidateKey(calculator.candidate)
									: null
							}
							onSelect={openCalculator}
						/>
						<details className="disclosure table-help">
							<summary>Как читаются связки</summary>
							<p>
								Предварительные связки Paper по ставкам HookScreener. Из часовой
								ставки Short вычитаем часовую ставку Long. Разница выражена в
								процентных пунктах.
							</p>
							<p>
								Кнопка «Рассчитать» открывает проверку биржевых данных, объёмов
								и маржи.
							</p>
						</details>
					</>
				)}
				{catalogError && (
					<p role="alert">Не удалось обновить инструменты. {catalogError}</p>
				)}
				{linkedVenueCount === 2 && snapshot?.catalogIncomplete && (
					<p role="status">
						Часть спецификаций не загрузилась. Поиск использует проверенные
						инструменты.
					</p>
				)}
				{calculator && (
					<TradeCalculator
						key={calculator.opening}
						candidate={calculator.candidate}
						coin={calculator.candidate?.coin ?? "ETH"}
						onClose={closeCalculator}
					/>
				)}
			</section>
			{snapshot && (
				<section className="overview" aria-labelledby="overview-title">
					<h3 id="overview-title">Обзор ставок</h3>
					<RateTable
						snapshot={snapshot}
						query={query}
						noConnectedVenues={filters.connectedOnly && linkedVenueCount === 0}
					/>
				</section>
			)}
			{configured && !snapshot && !refreshError && (
				<p>Нажмите «Обновить ставки», чтобы получить снимок.</p>
			)}
		</section>
	);
}
