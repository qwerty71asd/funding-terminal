import { useId, useMemo, useState } from "react";
import {
	alignDecimal,
	compareDecimal,
	decimalParts,
	type RateQuery,
} from "./filters";

type SnapshotStaleReason = "tooOld" | "futureTimestamp";
type RateStaleReason = SnapshotStaleReason | "snapshotStale" | "fundingPassed";

type RateRow = {
	coin: string;
	venue: string;
	hourlyPct: string;
	intervalPct: string | null;
	eightHourPct: string | null;
	intervalHours: number;
	nextFundingMs: number;
	updatedMs: number;
	staleReason: RateStaleReason | null;
};

type RateGroup = {
	coin: string;
	rates: RateRow[];
	spreadEightHoursPct: string | null;
};

export type RateSnapshot = {
	plan: string;
	delaySeconds: number;
	freshnessMs: number;
	checkedAtMs: number;
	staleReason: SnapshotStaleReason | null;
	rejectedRows: number;
	rateGroups: RateGroup[];
};

export const utc = new Intl.DateTimeFormat("ru-RU", {
	timeZone: "UTC",
	dateStyle: "short",
	timeStyle: "medium",
});

const venueNames = new Map([
	["bybit", "Bybit"],
	["bybit_futures", "Bybit"],
	["okx", "OKX"],
	["okx_futures", "OKX"],
	["binance_futures", "Binance"],
	["aster_futures", "Aster"],
	["bitget_futures", "Bitget"],
	["gate_futures", "Gate"],
	["hyperliquid_futures", "Hyperliquid"],
	["kraken_futures", "Kraken"],
	["kucoin_futures", "KuCoin"],
	["mexc_futures", "MEXC"],
]);

export function venueName(tag: string) {
	return venueNames.get(tag) ?? tag;
}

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

const sortLabels = {
	coin: "Монета",
	long: "Long",
	short: "Short",
	spread: "Разница за 8 ч",
};

type SortField = keyof typeof sortLabels;
type Sort = { field: SortField; direction: "ascending" | "descending" };

function formatDuration(seconds: number) {
	return `${Math.floor(seconds / 60)} мин ${seconds % 60} с`;
}

function formatAge(checkedAtMs: number, timestampMs: number) {
	const ageMs = checkedAtMs - timestampMs;
	const duration = formatDuration(Math.ceil(Math.abs(ageMs) / 1000));
	return ageMs < 0 ? `На ${duration} позже проверки` : `Возраст: ${duration}`;
}

function displayDecimal(value: string) {
	return value.replace(".", ",");
}

function filteredSpread(low: RateRow, high: RateRow) {
	const a = decimalParts(low.hourlyPct);
	const b = decimalParts(high.hourlyPct);
	let scale = Math.max(a.scale, b.scale);
	let coefficient = (alignDecimal(b, scale) - alignDecimal(a, scale)) * 8n;
	while (scale > 0 && coefficient % 10n === 0n) {
		coefficient /= 10n;
		scale -= 1;
	}
	// Match the backend's 96-bit Decimal limits without rounding a spread.
	if (coefficient >= 2n ** 96n) return null;
	if (scale === 0) return coefficient.toString();
	const digits = coefficient.toString().padStart(scale + 1, "0");
	return `${digits.slice(0, -scale)}.${digits.slice(-scale)}`;
}

function extremes(group: RateGroup) {
	const first = group.rates[0];
	const last = group.rates.at(-1);
	if (
		!first ||
		!last ||
		first === last ||
		compareDecimal(first.hourlyPct, last.hourlyPct) === 0
	) {
		return { long: undefined, short: undefined };
	}
	return { long: first, short: last };
}

function compareCoins(left: string, right: string) {
	return (
		left.localeCompare(right, "en") ||
		(left > right ? 1 : left < right ? -1 : 0)
	);
}

function orderGroups(groups: RateGroup[], sort: Sort) {
	const orientation = sort.direction === "ascending" ? 1 : -1;
	if (sort.field === "coin") {
		return [...groups].sort(
			(left, right) => orientation * compareCoins(left.coin, right.coin),
		);
	}

	const { field } = sort;
	return groups
		.map((group) => {
			const value =
				field === "spread"
					? group.spreadEightHoursPct
					: (extremes(group)[field]?.eightHourPct ?? null);
			return { group, value };
		})
		.sort((left, right) => {
			if (left.value === null && right.value !== null) return 1;
			if (left.value !== null && right.value === null) return -1;
			const byValue =
				left.value !== null && right.value !== null
					? orientation * compareDecimal(left.value, right.value)
					: 0;
			return byValue || compareCoins(left.group.coin, right.group.coin);
		})
		.map(({ group }) => group);
}

function MissingRate({ label = "Значение недоступно" }: { label?: string }) {
	return (
		<>
			<span aria-hidden="true">—</span>
			<span className="visually-hidden">{label}</span>
		</>
	);
}

function RateValue({
	value,
	percent = true,
}: {
	value: string | null;
	percent?: boolean;
}) {
	if (value === null) return <MissingRate />;
	return (
		<span className="numeric rate-value">
			{displayDecimal(value)}
			{percent && <span className="rate-unit"> %</span>}
		</span>
	);
}

function RateLeg({ row }: { row: RateRow | undefined }) {
	if (!row) return <MissingRate label="Нет стороны для сравнения" />;
	return (
		<>
			<RateValue value={row.eightHourPct} />
			<bdi className="rate-venue-name">{venueName(row.venue)}</bdi>
		</>
	);
}

function rateRange(rates: RateRow[]) {
	const values = rates.map((row) => decimalParts(row.hourlyPct));
	const scale = Math.max(...values.map((value) => value.scale));
	const aligned = values.map((value) => alignDecimal(value, scale));
	const min = aligned[0];
	const spread = aligned[aligned.length - 1] - min;
	const laneEnds: number[] = [];
	const points = aligned.map((value) => {
		const offset =
			spread === 0n
				? 50
				: Number(((value - min) * 10_000n + spread / 2n) / spread) / 100;
		// Use separate tracks for equal or close values so every venue remains visible.
		const freeLane = laneEnds.findIndex((end) => offset - end >= 8);
		const lane = freeLane === -1 ? laneEnds.length : freeLane;
		laneEnds[lane] = offset;
		return { offset, lane };
	});
	return { points, lanes: laneEnds.length, sameRate: spread === 0n };
}

function RateRange({ rates }: { rates: RateRow[] }) {
	if (rates.length === 0) return <MissingRate />;
	const { points, lanes, sameRate } = rateRange(rates);
	const minimum = rates[0];
	const maximum = rates[rates.length - 1];
	return (
		<div className="rate-range">
			<div className={`rate-range-labels${sameRate ? " single-value" : ""}`}>
				<span className="numeric">{displayDecimal(minimum.hourlyPct)}</span>
				{!sameRate && (
					<span className="numeric">{displayDecimal(maximum.hourlyPct)}</span>
				)}
			</div>
			<div
				className="rate-range-track"
				aria-hidden="true"
				style={{ height: `${lanes * 0.72}rem` }}
			>
				{points.map(({ offset, lane }, index) => {
					const row = rates[index];
					return (
						<span
							key={row.venue}
							className="rate-range-dot"
							data-extreme={
								!sameRate && index === 0
									? "low"
									: !sameRate && index === rates.length - 1
										? "high"
										: undefined
							}
							data-stale={row.staleReason !== null || undefined}
							title={`${venueName(row.venue)} · ставка за час ${displayDecimal(row.hourlyPct)}%`}
							style={{ left: `${offset}%`, top: `${lane * 0.72}rem` }}
						/>
					);
				})}
			</div>
		</div>
	);
}

function RateDetails({
	group,
	checkedAtMs,
}: {
	group: RateGroup;
	checkedAtMs: number;
}) {
	return (
		<table className="rate-details">
			<caption>
				Площадки для <bdi>{group.coin}</bdi> · время в UTC
			</caption>
			<thead>
				<tr>
					<th scope="col">Площадка</th>
					<th scope="col">
						Ставка за час
						<span className="rate-column-unit">проценты</span>
					</th>
					<th scope="col">
						За интервал
						<span className="rate-column-unit">проценты</span>
					</th>
					<th scope="col">
						За 8 ч<span className="rate-column-unit">проценты</span>
					</th>
					<th scope="col">Ближайшая выплата</th>
					<th scope="col">Обновлено</th>
				</tr>
			</thead>
			<tbody>
				{group.rates.map((row) => (
					<tr className="rate-venue-row" key={row.venue} data-venue={row.venue}>
						<th scope="row">
							<bdi>{venueName(row.venue)}</bdi>
						</th>
						<td>
							<span className="numeric rate-value">
								{displayDecimal(row.hourlyPct)}
							</span>
						</td>
						<td>
							<RateValue value={row.intervalPct} />
							<span className="rate-age">{row.intervalHours} ч</span>
						</td>
						<td>
							<RateValue value={row.eightHourPct} />
						</td>
						<td className="numeric">
							<span className="rate-detail-time">
								{utc.format(row.nextFundingMs)}
							</span>
						</td>
						<td className="numeric">
							<span className="rate-detail-time">
								{utc.format(row.updatedMs)}
							</span>
							<span className="rate-age">
								{formatAge(checkedAtMs, row.updatedMs)}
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
	);
}

function RateGroupRows({
	group,
	checkedAtMs,
}: {
	group: RateGroup;
	checkedAtMs: number;
}) {
	const [expanded, setExpanded] = useState(false);
	const detailId = useId();
	const { long, short } = extremes(group);
	const warning = group.rates.some((row) => row.staleReason !== null);
	return (
		<>
			<tr className="rate-group-row" data-coin={group.coin}>
				<th scope="row">
					<bdi className="rate-coin">{group.coin}</bdi>
					{warning && <span className="row-warning">Есть предупреждения</span>}
					<button
						type="button"
						className="rate-disclosure"
						aria-expanded={expanded}
						aria-controls={detailId}
						aria-label={`Все биржи ${group.coin}`}
						onClick={() => setExpanded(!expanded)}
					>
						<span aria-hidden="true">{expanded ? "▾" : "▸"}</span> Все биржи (
						{group.rates.length})
					</button>
				</th>
				<td>
					<RateLeg row={long} />
				</td>
				<td>
					<RateLeg row={short} />
				</td>
				<td>
					<RateValue value={group.spreadEightHoursPct} percent={false} />
					{group.rates.length === 1 && (
						<span className="rate-age">Одна площадка</span>
					)}
					{group.rates.length > 1 && !long && (
						<span className="rate-age">Ставки равны</span>
					)}
				</td>
				<td>
					<RateRange rates={group.rates} />
				</td>
			</tr>
			<tr className="rate-detail-row" id={detailId} hidden={!expanded}>
				<td colSpan={5}>
					{expanded && <RateDetails group={group} checkedAtMs={checkedAtMs} />}
				</td>
			</tr>
		</>
	);
}

function RateOverview({
	groups,
	checkedAtMs,
}: {
	groups: RateGroup[];
	checkedAtMs: number;
}) {
	const [sort, setSort] = useState<Sort>({
		field: "coin",
		direction: "ascending",
	});
	const rows = useMemo(() => orderGroups(groups, sort), [groups, sort]);

	function toggleSort(field: SortField) {
		setSort((current) => ({
			field,
			direction:
				current.field === field
					? current.direction === "ascending"
						? "descending"
						: "ascending"
					: field === "coin"
						? "ascending"
						: "descending",
		}));
	}

	return (
		<>
			<details className="disclosure table-help rate-method">
				<summary>Как сравниваются ставки</summary>
				<p>
					Long показывает самую низкую ставку за 8 часов, Short — самую высокую.
					Для сравнения умножаем каждую часовую ставку на 8 и вычитаем меньшую
					из большей. Процентные пункты — единица разницы между процентами.
					Например, разница между −0,03% и +0,02% составляет 0,05 процентного
					пункта.
				</p>
				<p>
					Каждая точка на шкале — одна площадка. Края диапазона показывают самую
					низкую и самую высокую ставки за час. Фактические выплаты зависят от
					интервала и времени расчёта на каждой бирже.
				</p>
			</details>
			<div className="table-scroll rate-scroll">
				<table className="rate-overview" aria-labelledby="overview-title">
					<thead>
						<tr>
							{(Object.keys(sortLabels) as SortField[]).map((field) => (
								<th
									scope="col"
									key={field}
									aria-sort={sort.field === field ? sort.direction : undefined}
								>
									<button
										type="button"
										className="rate-sort"
										aria-label={sortLabels[field]}
										onClick={() => toggleSort(field)}
									>
										{sortLabels[field]}
										<span className="rate-sort-icon" aria-hidden="true">
											{sort.field !== field
												? "↕"
												: sort.direction === "ascending"
													? "↑"
													: "↓"}
										</span>
									</button>
									{(field === "long" || field === "short") && (
										<span className="rate-column-unit">
											проценты за 8 часов
										</span>
									)}
									{field === "spread" && (
										<span className="rate-column-unit">процентные пункты</span>
									)}
								</th>
							))}
							<th scope="col">
								Разброс ставок
								<span className="rate-column-unit">проценты за час</span>
							</th>
						</tr>
					</thead>
					<tbody>
						{rows.map((group) => (
							<RateGroupRows
								key={group.coin}
								group={group}
								checkedAtMs={checkedAtMs}
							/>
						))}
					</tbody>
				</table>
			</div>
		</>
	);
}

export function RateTable({
	snapshot,
	query,
	noConnectedVenues,
}: {
	snapshot: RateSnapshot;
	query: RateQuery | undefined;
	noConnectedVenues: boolean;
}) {
	const loadedCoins = useMemo(
		() => new Set(snapshot.rateGroups.map((group) => group.coin.toUpperCase())),
		[snapshot.rateGroups],
	);
	const missingCoins = query
		? [...query.requestedCoins].filter((coin) => !loadedCoins.has(coin))
		: [];
	const groups = useMemo(() => {
		if (!query) return [];
		return snapshot.rateGroups.flatMap((group) => {
			if (!query.matchesCoin(group.coin)) return [];
			const rates = group.rates.filter((rate) =>
				query.matchesRate(rate.venue, rate.hourlyPct, rate.nextFundingMs),
			);
			if (rates.length === 0) return [];
			if (rates.length === group.rates.length) return [group];
			return [
				{
					coin: group.coin,
					rates,
					spreadEightHoursPct:
						rates.length > 1
							? filteredSpread(rates[0], rates[rates.length - 1])
							: null,
				},
			];
		});
	}, [query, snapshot.rateGroups]);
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
				{query
					? `Показано монет: ${groups.length} из ${snapshot.rateGroups.length}.`
					: `Монет в снимке: ${snapshot.rateGroups.length}.`}
				{snapshot.plan.toUpperCase() === "BASIC" &&
					" BASIC охватывает до 50 крупнейших монет."}
			</p>
			{missingCoins.length > 0 && (
				<p role="status">
					В загруженном снимке нет ставок для{" "}
					<bdi>{missingCoins.join(", ")}</bdi>.
				</p>
			)}
			{snapshot.rejectedRows > 0 && (
				<p>Пропущено строк: {snapshot.rejectedRows}.</p>
			)}
			{!query ? null : noConnectedVenues ? (
				<p role="status">
					Подключите хотя бы одну биржу, чтобы увидеть её ставки.
				</p>
			) : snapshot.rateGroups.length === 0 ? (
				<p>В снимке нет ставок для отображения.</p>
			) : groups.length === 0 ? (
				<p role="status">В снимке нет ставок по выбранным фильтрам.</p>
			) : (
				<RateOverview groups={groups} checkedAtMs={snapshot.checkedAtMs} />
			)}
		</>
	);
}
