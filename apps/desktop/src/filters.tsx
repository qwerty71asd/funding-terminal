export const emptyFilters = {
	connectedOnly: false,
	coins: "",
	minRate: "",
	maxRate: "",
	fromFunding: "",
	toFunding: "",
};

type FilterValues = typeof emptyFilters;

export type RateQuery = {
	requestedCoins: ReadonlySet<string>;
	matchesCoin: (coin: string) => boolean;
	matchesRate: (venue: string, hourlyPct: string, fundingMs: number) => boolean;
};

// Fixed-point values arrive from the backend as plain decimal strings.
export function decimalParts(value: string) {
	const [whole, fraction = ""] = value.split(".");
	return { coefficient: BigInt(whole + fraction), scale: fraction.length };
}

export function alignDecimal(
	decimal: ReturnType<typeof decimalParts>,
	scale: number,
) {
	return decimal.coefficient * 10n ** BigInt(scale - decimal.scale);
}

export function compareDecimal(left: string, right: string) {
	const a = decimalParts(left);
	const b = decimalParts(right);
	const scale = Math.max(a.scale, b.scale);
	const first = alignDecimal(a, scale);
	const second = alignDecimal(b, scale);
	return first === second ? 0 : first < second ? -1 : 1;
}

function parseRate(value: string) {
	const normalized = value.trim().replace(",", ".").replace(/^−/, "-");
	if (!normalized) return null;
	if (!/^[+-]?(?:\d{1,29}(?:\.\d{0,28})?|\.\d{1,28})$/.test(normalized)) {
		return undefined;
	}
	return normalized.replace(/^([+-]?)\./, (_, sign) => `${sign}0.`);
}

export function prepareFilters(
	values: FilterValues,
	linkedVenues: readonly string[],
) {
	const min = parseRate(values.minRate);
	const max = parseRate(values.maxRate);
	if (min === undefined || max === undefined) {
		return { error: "Введите ставки числом, например −0,005." };
	}
	if (min !== null && max !== null && compareDecimal(min, max) > 0) {
		return {
			error: "Начальная ставка должна быть меньше конечной или равна ей.",
		};
	}
	const from = values.fromFunding
		? Date.parse(`${values.fromFunding}Z`)
		: -Infinity;
	const to = values.toFunding ? Date.parse(`${values.toFunding}Z`) : Infinity;
	if (Number.isNaN(from) || Number.isNaN(to) || from > to) {
		return {
			error:
				"Укажите корректное окно выплат. Начало должно быть не позже конца.",
		};
	}

	const coins = new Set(
		values.coins
			.toUpperCase()
			.split(/[\s,]+/)
			.filter(Boolean),
	);
	const query: RateQuery = {
		requestedCoins: coins,
		matchesCoin: (coin) => coins.size === 0 || coins.has(coin.toUpperCase()),
		matchesRate: (venue, hourlyPct, fundingMs) =>
			(!values.connectedOnly ||
				linkedVenues.includes(venue.replace(/_futures$/, ""))) &&
			(min === null || compareDecimal(hourlyPct, min) >= 0) &&
			(max === null || compareDecimal(hourlyPct, max) <= 0) &&
			fundingMs >= from &&
			fundingMs <= to,
	};
	return { query };
}

export function FilterControls({
	values,
	onChange,
	error,
}: {
	values: FilterValues;
	onChange: (value: FilterValues) => void;
	error: string | undefined;
}) {
	const activeCount = [
		values.connectedOnly,
		/[^\s,]/.test(values.coins),
		values.minRate.trim() || values.maxRate.trim(),
		values.fromFunding || values.toFunding,
	].filter(Boolean).length;

	return (
		<>
			<details id="market-filter-settings" className="disclosure">
				<summary>
					<span>Фильтры</span>
					{activeCount > 0 && (
						<>
							<span className="visually-hidden">Активных фильтров</span>
							<span className="filter-count">{activeCount}</span>
						</>
					)}
				</summary>
				<fieldset className="market-filters" aria-describedby="filter-help">
					<legend className="visually-hidden">Фильтры ставок и связок</legend>
					<label className="filter-checkbox">
						<input
							type="checkbox"
							checked={values.connectedOnly}
							onChange={(event) =>
								onChange({ ...values, connectedOnly: event.target.checked })
							}
						/>
						Только подключённые биржи
					</label>
					<div className="filter-fields">
						<label>
							Монеты
							<input
								value={values.coins}
								placeholder="BTC, ETH"
								spellCheck={false}
								onChange={(event) =>
									onChange({ ...values, coins: event.target.value })
								}
							/>
						</label>
						<label>
							Ставка от, % за час
							<input
								value={values.minRate}
								inputMode="decimal"
								onChange={(event) =>
									onChange({ ...values, minRate: event.target.value })
								}
							/>
						</label>
						<label>
							Ставка до, % за час
							<input
								value={values.maxRate}
								inputMode="decimal"
								onChange={(event) =>
									onChange({ ...values, maxRate: event.target.value })
								}
							/>
						</label>
						<label>
							Выплата от, UTC
							<input
								type="datetime-local"
								value={values.fromFunding}
								onChange={(event) =>
									onChange({ ...values, fromFunding: event.target.value })
								}
							/>
						</label>
						<label>
							Выплата до, UTC
							<input
								type="datetime-local"
								value={values.toFunding}
								onChange={(event) =>
									onChange({ ...values, toFunding: event.target.value })
								}
							/>
						</label>
					</div>
					<p id="filter-help">
						Монеты указываются через запятую или пробел. Границы включены,
						пустое поле снимает ограничение. Время вводится в UTC (всемирное
						координированное время). У связки проверяются обе стороны.
					</p>
					<button
						className="secondary"
						type="button"
						onClick={() => onChange(emptyFilters)}
					>
						Сбросить фильтры
					</button>
				</fieldset>
			</details>
			{error && <p role="alert">{error}</p>}
		</>
	);
}
