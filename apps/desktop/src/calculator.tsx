import { invoke } from "@tauri-apps/api/core";
import { type FormEvent, useEffect, useRef, useState } from "react";
import { utc, venueName } from "./rates";

export type CalculatorCandidate = {
	longVenue: string;
	shortVenue: string;
	longInstrument: string;
	shortInstrument: string;
};

type LegSource = {
	venue: string;
	instrument: string;
	source: string;
	checkedAtMs: number;
	fundingObservedAtMs: number | null;
	bookObservedAtMs: number | null;
	expiresAtMs: number | null;
	fundingRatePct: string | null;
	intervalMinutes: number | null;
	nextFundingMs: number | null;
	accountAvailableUsdt: string | null;
	accountMaxLeverage: string | null;
	accountEnvironment: string | null;
	accountLeverageSource: string | null;
	accountWarning: string | null;
	takerFeePct: string | null;
	error: string | null;
};

type Sources = {
	snapshotId: number;
	example: boolean;
	legs: LegSource[];
};

type Fill = {
	averagePrice: string;
	notional: string;
	fee: string;
	impactPct: string;
};

type LegPlan = {
	quantity: string;
	baseQuantity: string;
	leverage: string;
	availableMargin: string;
	quantityStep: string;
	basePerContract: string;
	minQuantity: string;
	minNotional: string;
	priceTick: string;
	takerFeePct: string;
	entry: Fill | null;
	exit: Fill | null;
	initialMargin: string | null;
	requiredMargin: string | null;
	issues: string[];
};

type TradePlan = {
	long: LegPlan;
	short: LegPlan;
	residualBase: string;
	residualUsdt: string;
	residualAboveLimit: boolean;
	fundingEvents: { side: "long" | "short"; atMs: number; amount: string }[];
	fundingTotal: string;
	feesTotal: string | null;
	fundingAfterFees: string | null;
	referencePrice: string;
};

type Request = {
	longBalance: string;
	shortBalance: string;
	notional: string;
	leverage: string;
	horizonMinutes: number;
	longFeePct: string | null;
	shortFeePct: string | null;
	longAccountCap: string | null;
	shortAccountCap: string | null;
};

const defaults: Request = {
	longBalance: "50",
	shortBalance: "50",
	notional: "100",
	leverage: "3",
	horizonMinutes: 480,
	longFeePct: null,
	shortFeePct: null,
	longAccountCap: null,
	shortAccountCap: null,
};

type Fields = Record<keyof Request, string>;

const sideLabel = ["Long", "Short"] as const;
const feeKeys = ["longFeePct", "shortFeePct"] as const;
const capKeys = ["longAccountCap", "shortAccountCap"] as const;
const decimal = /^\d+(\.\d+)?$/;

function number(value: string) {
	return value.replace(".", ",");
}

function measure(value: string | null | undefined, unit: string) {
	return value == null ? "—" : `${number(value)} ${unit}`;
}

function time(at: number | null) {
	return at === null ? "—" : `${utc.format(at)} UTC`;
}

function reason(error: unknown, fallback: string) {
	return typeof error === "string" ? error : fallback;
}

function sourceArgs(candidate: CalculatorCandidate | null) {
	if (candidate === null) return { candidate };
	const { longVenue, shortVenue, longInstrument, shortInstrument } = candidate;
	return {
		candidate: { longVenue, shortVenue, longInstrument, shortInstrument },
	};
}

function SourceCard({
	leg,
	side,
	expired,
}: {
	leg: LegSource;
	side: string;
	expired: boolean;
}) {
	const venue = venueName(leg.venue);
	const environment = leg.accountEnvironment === "demo" ? "Demo" : "Testnet";
	return (
		<div className="trade-source">
			<h4>
				{side} · {venue} <span>{leg.instrument}</span>
			</h4>
			<p>{leg.source}</p>
			<dl className="trade-source-facts numeric">
				<div>
					<dt>Проверено</dt>
					<dd>{time(leg.checkedAtMs)}</dd>
				</div>
				<div>
					<dt>Ставка за период</dt>
					<dd>
						{measure(leg.fundingRatePct, "%")}
						{leg.intervalMinutes !== null && ` за ${leg.intervalMinutes} мин`}
					</dd>
				</div>
				<div>
					<dt>Ближайшая выплата</dt>
					<dd>{time(leg.nextFundingMs)}</dd>
				</div>
				<div>
					<dt>Время ставки на бирже</dt>
					<dd>{time(leg.fundingObservedAtMs)}</dd>
				</div>
				<div>
					<dt>Время стакана на бирже</dt>
					<dd>{time(leg.bookObservedAtMs)}</dd>
				</div>
				<div>
					<dt>Комиссия тейкера</dt>
					<dd>{measure(leg.takerFeePct, "% за операцию")}</dd>
				</div>
				{leg.accountEnvironment && (
					<>
						<div>
							<dt>Свободно на аккаунте ({environment})</dt>
							<dd>{measure(leg.accountAvailableUsdt, "USDT")}</dd>
						</div>
						<div>
							<dt>Предел плеча аккаунта</dt>
							<dd>{measure(leg.accountMaxLeverage, "×")}</dd>
							{leg.accountLeverageSource && (
								<dd>{leg.accountLeverageSource}</dd>
							)}
						</div>
					</>
				)}
			</dl>
			{leg.accountWarning && (
				<p className="row-warning">{leg.accountWarning}</p>
			)}
			{(leg.error || expired) && (
				<p className="row-warning" role="status">
					{leg.error || "Биржевые данные устарели."} Обновите данные {venue}.
				</p>
			)}
		</div>
	);
}

function TradeResult({
	plan,
	legs,
	coin,
	horizonMinutes,
}: {
	plan: TradePlan;
	legs: readonly LegSource[];
	coin: string;
	horizonMinutes: number;
}) {
	const priceUnit = `USDT/${coin}`;
	const names = legs.map((leg) => venueName(leg.venue));
	const quantityUnits = names.map((name) => (name === "OKX" ? "контр." : coin));
	const rows: [string, (leg: LegPlan, quantityUnit: string) => string][] = [
		["Эффективное плечо", (leg) => measure(leg.leverage, "×")],
		["Объём после округления", (leg, unit) => measure(leg.quantity, unit)],
		["Экспозиция после округления", (leg) => measure(leg.baseQuantity, coin)],
		["Номинал входа", (leg) => measure(leg.entry?.notional, "USDT")],
		["Номинал выхода", (leg) => measure(leg.exit?.notional, "USDT")],
		[
			"Средняя цена входа",
			(leg) => measure(leg.entry?.averagePrice, priceUnit),
		],
		[
			"Средняя цена выхода",
			(leg) => measure(leg.exit?.averagePrice, priceUnit),
		],
		["Проскальзывание входа", (leg) => measure(leg.entry?.impactPct, "%")],
		["Проскальзывание выхода", (leg) => measure(leg.exit?.impactPct, "%")],
		["Комиссия входа", (leg) => measure(leg.entry?.fee, "USDT")],
		["Комиссия выхода", (leg) => measure(leg.exit?.fee, "USDT")],
		["Начальная маржа", (leg) => measure(leg.initialMargin, "USDT")],
		[
			"Требуется с резервом на комиссии",
			(leg) => measure(leg.requiredMargin, "USDT"),
		],
		["Доступно для расчёта", (leg) => measure(leg.availableMargin, "USDT")],
	];
	const limits: typeof rows = [
		[
			"Множитель объёма",
			(leg, unit) =>
				unit === coin ? "—" : measure(leg.basePerContract, `${coin}/контр.`),
		],
		["Шаг объёма", (leg, unit) => measure(leg.quantityStep, unit)],
		["Минимальный объём", (leg, unit) => measure(leg.minQuantity, unit)],
		["Минимальный номинал", (leg) => measure(leg.minNotional, "USDT")],
		["Шаг цены", (leg) => measure(leg.priceTick, priceUnit)],
		[
			"Ставка комиссии тейкера",
			(leg) => measure(leg.takerFeePct, "% за операцию"),
		],
	];
	return (
		<div className="trade-result">
			<dl className="trade-summary numeric">
				<div>
					<dt>Funding за {horizonMinutes} мин</dt>
					<dd>{measure(plan.fundingTotal, "USDT")}</dd>
				</div>
				<div>
					<dt>Комиссии входа и выхода</dt>
					<dd>{measure(plan.feesTotal, "USDT")}</dd>
				</div>
				<div>
					<dt>Funding за вычетом комиссий</dt>
					<dd>{measure(plan.fundingAfterFees, "USDT")}</dd>
					<dd>Итог учитывает только выплаты и комиссии.</dd>
				</div>
				<div>
					<dt>Остаточная экспозиция</dt>
					<dd>
						{measure(plan.residualBase, coin)} (
						{measure(plan.residualUsdt, "USDT")})
					</dd>
					{plan.residualAboveLimit && (
						<dd className="row-warning">Модуль остатка выше 1 USDT</dd>
					)}
				</div>
			</dl>
			{([plan.long, plan.short] as const).map(
				(leg, index) =>
					leg.issues.length > 0 && (
						<div role="status" key={sideLabel[index]} className="trade-issue">
							<strong>
								{sideLabel[index]} · {names[index]}
							</strong>
							<ul>
								{leg.issues.map((issue) => (
									<li key={issue}>{issue}</li>
								))}
							</ul>
						</div>
					),
			)}
			<div className="table-scroll">
				<table className="trade-table numeric">
					<caption>Параметры ног</caption>
					<thead>
						<tr>
							<th scope="col">Показатель</th>
							<th scope="col">Long · {names[0]}</th>
							<th scope="col">Short · {names[1]}</th>
						</tr>
					</thead>
					<tbody>
						{rows.map(([label, display]) => (
							<tr key={label}>
								<th scope="row">{label}</th>
								<td>{display(plan.long, quantityUnits[0])}</td>
								<td>{display(plan.short, quantityUnits[1])}</td>
							</tr>
						))}
					</tbody>
				</table>
			</div>
			<div className="table-scroll">
				<table className="trade-table numeric">
					<caption>Расчётные выплаты за {horizonMinutes} мин</caption>
					<thead>
						<tr>
							<th scope="col">Время, UTC</th>
							<th scope="col">Нога</th>
							<th scope="col">Сумма, USDT</th>
						</tr>
					</thead>
					<tbody>
						{plan.fundingEvents.length === 0 ? (
							<tr>
								<td colSpan={3}>В горизонте нет выплат.</td>
							</tr>
						) : (
							plan.fundingEvents.map((event) => {
								const index = event.side === "long" ? 0 : 1;
								return (
									<tr key={`${event.side}-${event.atMs}`}>
										<td>{utc.format(event.atMs)}</td>
										<td>
											{sideLabel[index]} · {names[index]}
										</td>
										<td>{number(event.amount)}</td>
									</tr>
								);
							})
						)}
					</tbody>
				</table>
			</div>
			<details className="disclosure table-help trade-help">
				<summary>Формулы и ограничения</summary>
				<p>
					Funding — периодическая выплата между сторонами. При положительной
					ставке Long (покупка) платит, Short (продажа) получает. При
					отрицательной ставке знаки меняются. Сумма по событию равна объёму в{" "}
					{coin} × расчётную цену биржи (mark price) × ставку за период ÷ 100 с
					учётом стороны. Последующие события проецируются по текущим цене,
					ставке и интервалу каждой биржи. Будущая цена и ставка могут
					измениться.
				</p>
				<p>
					Запрошенный номинал делится на опорную цену{" "}
					{measure(plan.referencePrice, priceUnit)}. Это большая из двух лучших
					цен входа в стаканах. Так получается общая цель в {coin} для обеих
					ног. Объём заявки округляется вниз до биржевого шага. На Bybit объём
					указан в {coin}. На OKX экспозиция в {coin} равна количеству
					контрактов × множитель. Остаток равен экспозиции Long минус экспозиция
					Short. Для оценки в USDT он умножается на опорную цену. Плюс означает
					избыток Long, минус — Short.
				</p>
				<p>
					Средние цены входа и выхода рассчитаны по доступному объёму в текущем
					стакане. Проскальзывание показывает ухудшение средней цены
					относительно лучшей цены на нужной стороне стакана. Тейкер — участник,
					забирающий ликвидность из стакана. Комиссия на каждой операции равна
					её номиналу × процент комиссии ÷ 100. Начальная маржа равна номиналу
					входа ÷ плечо. Резерв включает оценку комиссий на вход и выход. Если
					известен свободный остаток аккаунта, расчёт берёт минимум из него и
					остатка Paper этой ноги.
				</p>
				<p>
					Пороги Paper по Q-02 составляют 60 с для ставки, 10 с для стакана,
					0,5% для проскальзывания и 1 USDT для модуля остаточной экспозиции.
					Расчёт использует текущий стакан для выхода и не включает изменение
					цены между входом и выходом в сумму funding за вычетом комиссий.
				</p>
				<div className="table-scroll">
					<table className="trade-table numeric">
						<caption>Ограничения инструментов</caption>
						<thead>
							<tr>
								<th scope="col">Ограничение</th>
								<th scope="col">{names[0]}</th>
								<th scope="col">{names[1]}</th>
							</tr>
						</thead>
						<tbody>
							{limits.map(([label, display]) => (
								<tr key={label}>
									<th scope="row">{label}</th>
									<td>{display(plan.long, quantityUnits[0])}</td>
									<td>{display(plan.short, quantityUnits[1])}</td>
								</tr>
							))}
						</tbody>
					</table>
				</div>
			</details>
		</div>
	);
}

export function TradeCalculator({
	candidate,
	coin,
	onClose,
}: {
	candidate: CalculatorCandidate | null;
	coin: string;
	onClose: () => void;
}) {
	const heading = useRef<HTMLHeadingElement>(null);
	const [sourceRequest, setSourceRequest] = useState(() =>
		sourceArgs(candidate),
	);
	const [sources, setSources] = useState<Sources | null>(null);
	const [loading, setLoading] = useState(true);
	const [sourceError, setSourceError] = useState("");
	const [formError, setFormError] = useState("");
	const [planError, setPlanError] = useState("");
	const [request, setRequest] = useState<Request | null>(defaults);
	const [fields, setFields] = useState<Fields>({
		...defaults,
		horizonMinutes: String(defaults.horizonMinutes),
		longFeePct: "",
		shortFeePct: "",
		longAccountCap: "",
		shortAccountCap: "",
	});
	const [plan, setPlan] = useState<TradePlan | null>(null);
	const [calculating, setCalculating] = useState(false);
	const [now, setNow] = useState(Date.now);
	const expired = (leg: LegSource) =>
		sources?.example === false &&
		leg.expiresAtMs !== null &&
		now >= leg.expiresAtMs;
	const hasExpired = sources?.legs.some(expired) ?? false;
	const anyUnavailable =
		sources?.legs.some((leg) => leg.error !== null) ?? false;
	const needsFee =
		sources?.legs.some(
			(leg, index) => leg.takerFeePct === null && !request?.[feeKeys[index]],
		) ?? false;

	useEffect(() => {
		heading.current?.focus();
	}, []);

	useEffect(() => {
		let active = true;
		invoke<Sources>("open_trade_calculator", sourceRequest)
			.then((result) => {
				if (!active) return;
				setNow(Date.now());
				setSources(result);
			})
			.catch((error) => {
				if (active)
					setSourceError(reason(error, "Не удалось проверить обе ноги."));
			})
			.finally(() => {
				if (active) setLoading(false);
			});
		return () => {
			active = false;
		};
	}, [sourceRequest]);

	useEffect(() => {
		if (!sources || sources.example) return;
		const deadlines = sources.legs.flatMap((leg) =>
			leg.expiresAtMs !== null && leg.expiresAtMs > now
				? [leg.expiresAtMs]
				: [],
		);
		if (deadlines.length === 0) return;
		const timer = window.setTimeout(
			() => setNow(Date.now()),
			Math.max(0, Math.min(...deadlines) - Date.now()),
		);
		return () => window.clearTimeout(timer);
	}, [sources, now]);

	useEffect(() => {
		if (!sources || !request || hasExpired || anyUnavailable || needsFee)
			return;
		let active = true;
		setCalculating(true);
		invoke<TradePlan>("calculate_trade", {
			snapshotId: sources.snapshotId,
			request,
		})
			.then((value) => {
				if (active) setPlan(value);
			})
			.catch((error) => {
				if (active) setPlanError(reason(error, "Не удалось выполнить расчёт."));
			})
			.finally(() => {
				if (active) setCalculating(false);
			});
		return () => {
			active = false;
		};
	}, [sources, request, hasExpired, anyUnavailable, needsFee]);

	function clearResult() {
		setPlan(null);
		setPlanError("");
		setCalculating(false);
	}

	function refresh() {
		clearResult();
		setSources(null);
		setSourceError("");
		setLoading(true);
		setSourceRequest(sourceArgs(candidate));
	}

	function changeField(key: keyof Fields, value: string) {
		setFields((current) => ({ ...current, [key]: value }));
		setFormError("");
		setRequest(null);
		clearResult();
	}

	function submit(event: FormEvent<HTMLFormElement>) {
		event.preventDefault();
		const value = (key: keyof Fields) => fields[key].trim().replace(",", ".");
		const longBalance = value("longBalance");
		const shortBalance = value("shortBalance");
		const notional = value("notional");
		const leverage = value("leverage");
		const longFeePct = value("longFeePct") || null;
		const shortFeePct = value("shortFeePct") || null;
		const longAccountCap = value("longAccountCap") || null;
		const shortAccountCap = value("shortAccountCap") || null;
		if (
			![
				longBalance,
				shortBalance,
				notional,
				leverage,
				longFeePct,
				shortFeePct,
				longAccountCap,
				shortAccountCap,
			].every((input) => input === null || decimal.test(input))
		) {
			setFormError(
				"Введите суммы и плечо числами. Дробную часть отделяйте запятой или точкой.",
			);
			return;
		}
		const horizonMinutes = Number(fields.horizonMinutes);
		if (
			!Number.isSafeInteger(horizonMinutes) ||
			horizonMinutes < 1 ||
			horizonMinutes > 10080
		) {
			setFormError(
				"Укажите горизонт целым числом от 1 до 10 080 минут (7 дней).",
			);
			return;
		}
		setFormError("");
		clearResult();
		setRequest({
			longBalance,
			shortBalance,
			notional,
			leverage,
			horizonMinutes,
			longFeePct,
			shortFeePct,
			longAccountCap,
			shortAccountCap,
		});
		if (hasExpired || anyUnavailable) refresh();
	}

	const fieldsToShow: [keyof Fields, string, boolean][] = [
		[
			"longBalance",
			`Остаток Paper ${venueName(candidate?.longVenue ?? "bybit")}, USDT`,
			true,
		],
		[
			"shortBalance",
			`Остаток Paper ${venueName(candidate?.shortVenue ?? "okx")}, USDT`,
			true,
		],
		["notional", "Целевой номинал ноги, USDT", true],
		["leverage", "Запрошенное плечо, ×", true],
		["horizonMinutes", "Горизонт выплат, мин", true],
	];
	const assumptions: typeof fieldsToShow = [];
	for (const [index, leg] of sources?.legs.entries() ?? []) {
		const venue = venueName(leg.venue);
		if (!leg.error && leg.takerFeePct === null)
			assumptions.push([
				feeKeys[index],
				`Комиссия тейкера ${venue}, % за операцию`,
				true,
			]);
		if (!leg.error && leg.accountMaxLeverage === null && !sources?.example)
			assumptions.push([
				capKeys[index],
				`Предел плеча Paper ${venue}, × (по желанию)`,
				false,
			]);
	}

	return (
		<section
			id="trade-calculator"
			className="trade-calculator"
			aria-labelledby="trade-title"
		>
			<div className="section-heading">
				<h3 id="trade-title" ref={heading} tabIndex={-1}>
					Калькулятор сделки · {coin}
				</h3>
				<button type="button" onClick={onClose} className="secondary">
					Закрыть расчёт
				</button>
			</div>
			<p>
				{candidate
					? "Ставки и время расчёта берутся напрямую с бирж для каждой ноги."
					: "Учебные данные. Начальный капитал 100 USDT распределён между двумя площадками по 50 USDT."}
			</p>
			{loading && (
				<p role="status">
					{candidate ? "Проверяем Bybit и OKX…" : "Загружаем учебные данные…"}
				</p>
			)}
			{sourceError && <p role="alert">{sourceError}</p>}
			{sources && (
				<div className="trade-sources">
					{sources.legs.map((leg, index) => (
						<SourceCard
							key={leg.venue}
							leg={leg}
							side={sideLabel[index]}
							expired={expired(leg)}
						/>
					))}
				</div>
			)}
			{(sources || sourceError) && (
				<button
					type="button"
					onClick={refresh}
					className="secondary trade-refresh"
				>
					{candidate ? "Перепроверить обе ноги" : "Обновить учебные данные"}
				</button>
			)}
			{sources && (
				<form className="trade-form" onSubmit={submit}>
					<p id="trade-input-help">
						Остатки Paper и целевой номинал задаются отдельно. Плечо применяется
						с учётом лимитов биржи и аккаунта и ограничено 3×. Горизонт
						отсчитывается от расчёта.
					</p>
					<div className="trade-fields" aria-describedby="trade-input-help">
						{[...fieldsToShow, ...assumptions].map(([key, label, required]) => (
							<label key={key}>
								{label}
								<input
									inputMode={key === "horizonMinutes" ? "numeric" : "decimal"}
									value={fields[key]}
									onChange={(event) => changeField(key, event.target.value)}
									required={required}
								/>
							</label>
						))}
					</div>
					{assumptions.length > 0 && (
						<p className="trade-assumptions">
							Поля комиссии и лимита Paper задают допущения там, где аккаунт не
							вернул данные. Комиссия тейкера применяется при входе и выходе
							через стакан.
						</p>
					)}
					<div className="controls">
						<button type="submit" disabled={calculating && !hasExpired}>
							{hasExpired || anyUnavailable
								? "Перепроверить и пересчитать"
								: calculating
									? "Считаем…"
									: "Пересчитать"}
						</button>
					</div>
					{formError && <p role="alert">{formError}</p>}
				</form>
			)}
			{!hasExpired && planError && <p role="alert">{planError}</p>}
			{plan && sources && request && (
				<>
					{hasExpired && (
						<p className="trade-issue" role="status">
							Предыдущий расчёт · данные устарели.
						</p>
					)}
					<TradeResult
						plan={plan}
						legs={sources.legs}
						coin={coin}
						horizonMinutes={request.horizonMinutes}
					/>
				</>
			)}
		</section>
	);
}
